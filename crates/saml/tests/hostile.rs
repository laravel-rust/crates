//! Attacks on real messages, captured from SimpleSAMLphp 2.5.5 (xmlseclibs) and pysaml2 7.5.5
//! (xmlsec1) running locally, kept in `tests/fixtures/`.
//!
//! Every test starts from a message that passes every check, changes one thing, and checks the
//! answer: the attack must fail, and fail for the reason expected.

mod support;

use std::ops::Range;
use std::time::{Duration, Instant};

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

use support::Response;

/// The `acme` identity provider of the package tests, with the default security settings,
/// for responses built by `support::Response`.
fn acme() -> IdpConfig {
    let mut config = IdpConfig::default();
    config.idp.entity_id = support::IDP_ENTITY.to_owned();
    config.idp.sso_url = "https://idp.test/acme/sso".to_owned();
    config.idp.slo_url = Some("https://idp.test/acme/slo".to_owned());
    config.idp.x509_certs = vec![support::key("idp.crt")];
    config.sp.x509_cert = Some(support::key("sp.crt"));
    config.sp.private_key = Some(support::key("sp.key"));
    config
}

fn check_acme(xml: &str, config: &IdpConfig, pending: &[&str]) -> Checked {
    __check::response(
        "acme",
        config,
        support::APP_URL,
        xml,
        pending,
        support::now(),
    )
}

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
    for (dir, name, cbc) in [
        ("ssp", "ssp-both", false),
        ("ssp", "ssp-assertion", false),
        // SimpleSAMLphp encrypts with AES-128-CBC, and signs this Response.
        ("ssp", "ssp-encrypted", true),
        ("pysaml", "fx-py-both", false),
        // pysaml2 encrypts with Triple DES, and signs the Response.
        ("pysaml", "fx-py-3des", true),
        ("pysaml", "fx-py-gcm", false),
    ] {
        let fixture = load(dir, name);
        let config = settings_with(dir, |config| config.security.allow_cbc = cbc);
        let accepted = fixture
            .check_with(&fixture.xml, &config)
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
        // The Response's ID is given only when the Response itself is signed.
        let response_signed = root_signature(&fixture.xml).is_some();
        assert_eq!(accepted.response_id.is_some(), response_signed, "{name}");
    }
}

#[test]
fn cbc_is_refused_by_default_and_without_a_signed_response() {
    // CBC is off by default.
    for (dir, name) in [("ssp", "ssp-encrypted"), ("pysaml", "fx-py-3des")] {
        let fixture = load(dir, name);
        refused(
            fixture.check(&fixture.xml),
            &["encryption_algorithm_not_allowed"],
        );
    }
    // Allowed, it is still only decrypted when a verified Response signature covers it:
    // ssp-cbc signs only the assertion inside the encryption, and ssp-encrypted loses its
    // Response signature here.
    let allowed = settings_with("ssp", |config| config.security.allow_cbc = true);
    let inner = load("ssp", "ssp-cbc");
    refused(
        inner.check_with(&inner.xml, &allowed),
        &["encryption_algorithm_not_allowed"],
    );
    let outer = load("ssp", "ssp-encrypted");
    refused(
        outer.check_with(&without_root_signature(&outer.xml), &allowed),
        &["encryption_algorithm_not_allowed"],
    );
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
        config.security.want_assertions_signed = true;
        config.security.allow_cbc = true;
    });
    refused(
        encrypted.check_with(&encrypted.xml, &assertions),
        &["no_signed_assertion"],
    );

    let encryption = settings_with("ssp", |config| {
        config.security.want_assertions_encrypted = true;
        config.security.allow_cbc = true;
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
    // A NameID encrypted with AES-GCM inside a signed assertion.
    let mut response = Response::new(Some("_req"));
    response.encrypt_name_id = true;
    let mut acme = acme();
    acme.security.want_name_id_encrypted = true;
    let accepted = check_acme(&response.xml(), &acme, &["_req"]).expect("encrypted NameID");
    assert_eq!(accepted.name_id, response.name_id);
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
fn unsigned_cbc_is_refused_before_anything_is_decrypted() {
    // Nothing signs these ciphertexts: ssp-cbc signs only the assertion inside, and
    // ssp-encrypted's Response signature is taken out. With CBC an attacker can change the
    // plaintext blindly, and the time a changed one takes to refuse would tell them something
    // about it; so, CBC allowed or not, the answer is the same before any decryption.
    let allowed = settings_with("ssp", |config| config.security.allow_cbc = true);
    let inner = load("ssp", "ssp-cbc");
    let outer = load("ssp", "ssp-encrypted");
    let stripped = without_root_signature(&outer.xml);
    let mut answers = Vec::new();
    for xml in [inner.xml.clone(), stripped] {
        let cipher = content_cipher(&xml);
        let text = xml[cipher.clone()].to_owned();
        for changed in [
            text.clone(),
            flip(&text),
            flip_at(&text, 30),
            flip_last(&text),
            truncated(&text),
        ] {
            let message = replace(&xml, cipher.clone(), &changed);
            answers.push(
                inner
                    .check_with(&message, &allowed)
                    .map(|_| ())
                    .expect_err("refused"),
            );
        }
    }
    let first = answers[0].clone();
    assert_eq!(first.0, "encryption_algorithm_not_allowed");
    for answer in &answers {
        assert_eq!(answer, &first);
    }
}

#[test]
fn changed_gcm_ciphertexts_all_get_the_same_answer() {
    // pysaml2's AES-256-GCM response without its Response signature: the tag catches every
    // change, and every failure, whatever was changed, reads the same.
    let fixture = load("pysaml", "fx-py-gcm");
    let xml = without_root_signature(&fixture.xml);
    let cipher = content_cipher(&xml);
    let text = xml[cipher.clone()].to_owned();
    let mut answers = Vec::new();
    for changed in [
        flip(&text),
        flip_at(&text, 30),
        flip_last(&text),
        truncated(&text),
    ] {
        let message = replace(&xml, cipher.clone(), &changed);
        answers.push(fixture.check(&message).map(|_| ()).expect_err("refused"));
    }
    let key = key_cipher(&xml);
    let changed = flip(&xml[key.clone()]);
    answers.push(
        fixture
            .check(&replace(&xml, key, &changed))
            .map(|_| ())
            .expect_err("refused"),
    );

    // One built here, with the assertion inside signed: the same answer again.
    let mut response = Response::new(Some("_req"));
    response.encrypt = Some(EncryptionAlgorithm::Aes128Gcm);
    let built = response.xml();
    check_acme(&built, &acme(), &["_req"]).expect("the unchanged one passes");
    let cipher = content_cipher(&built);
    let changed = flip(&built[cipher.clone()]);
    answers.push(
        check_acme(&replace(&built, cipher, &changed), &acme(), &["_req"])
            .map(|_| ())
            .expect_err("refused"),
    );

    let first = answers[0].clone();
    assert_eq!(first.0, "decryption_failed");
    for answer in &answers {
        assert_eq!(answer, &first);
    }
}

#[test]
fn encrypted_assertions_need_the_right_key_and_algorithms() {
    // pysaml2's AES-256-GCM response, signed.
    let gcm = load("pysaml", "fx-py-gcm");

    // Another key of the application.
    let other_key = settings_with("pysaml", |config| {
        config.sp.private_key = Some(read("keys/sp-next.key"));
        config.sp.x509_cert = Some(read("keys/sp-next.crt"));
    });
    refused(gcm.check_with(&gcm.xml, &other_key), &["decryption_failed"]);

    // No key at all.
    let no_key = settings_with("pysaml", |config| {
        config.sp.private_key = None;
        config.sp.x509_cert = None;
    });
    refused(gcm.check_with(&gcm.xml, &no_key), &["decryption_failed"]);

    // RSA PKCS #1 v1.5 key transport is refused before anything is decrypted.
    let rsa15 = swap(
        &without_root_signature(&gcm.xml),
        "http://www.w3.org/2001/04/xmlenc#rsa-oaep-mgf1p",
        "http://www.w3.org/2001/04/xmlenc#rsa-1_5",
    );
    refused(gcm.check(&rsa15), &["encryption_algorithm_not_allowed"]);

    // CBC and Triple DES are off unless allowed; GCM stays.
    let ssp_cbc = load("ssp", "ssp-encrypted");
    refused(
        ssp_cbc.check(&ssp_cbc.xml),
        &["encryption_algorithm_not_allowed"],
    );
    let triple_des = load("pysaml", "fx-py-3des");
    refused(
        triple_des.check(&triple_des.xml),
        &["encryption_algorithm_not_allowed"],
    );
    gcm.check(&gcm.xml).expect("GCM is allowed");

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
        // Logout requests must be signed by default; `lenient` doesn't require it.
        let config = settings(dir);
        let lenient = settings_with(dir, |config| {
            config.security.want_logout_requests_signed = false
        });
        let check = |query: &str, config: &IdpConfig| {
            __check::logout_request(idp, config, APP, Some(query), None, now)
        };
        let code = |query: &str, config: &IdpConfig| check(query, config).expect_err("refused").0;

        let (name_id, session_indexes) =
            check(&query, &config).unwrap_or_else(|error| panic!("{idp}: {error:?}"));
        assert!(!name_id.is_empty() && xml.contains(&name_id), "{idp}");
        let (_, _, was_signed) =
            __check::logout_request_signed(idp, &config, APP, Some(&query), None, now)
                .expect("signed");
        assert!(was_signed);
        if dir == "ssp" {
            assert_eq!(session_indexes.len(), 1);
        }

        // Without the signature.
        let unsigned: String = query
            .split('&')
            .filter(|field| !field.starts_with("Signature=") && !field.starts_with("SigAlg="))
            .collect::<Vec<_>>()
            .join("&");
        assert_eq!(code(&unsigned, &config), "no_signed_message");
        let (_, _, was_signed) =
            __check::logout_request_signed(idp, &lenient, APP, Some(&unsigned), None, now)
                .expect("unsigned is accepted when signatures aren't required");
        assert!(!was_signed);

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
        check(&sign(&xml, SignatureAlgorithm::RsaSha256), &config).expect("signed again");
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

        // Issued in the future, or too long ago (five minutes and the skew).
        let issued = parse(&xml)
            .root_element()
            .attribute("IssueInstant")
            .expect("issued")
            .to_owned();
        let future = swap(
            &xml,
            &format!("IssueInstant=\"{issued}\""),
            &format!("IssueInstant=\"{}\"", __private::time(now + 600)),
        );
        assert_eq!(
            code(&sign(&future, SignatureAlgorithm::RsaSha256), &config),
            "not_yet_valid"
        );
        let later = now + 300 + 180 + 10;
        let old = check(&sign(&xml, SignatureAlgorithm::RsaSha256), &config).map(|_| ());
        assert!(old.is_ok());
        assert_eq!(
            __check::logout_request(
                idp,
                &config,
                APP,
                Some(&sign(&xml, SignatureAlgorithm::RsaSha256)),
                None,
                later
            )
            .expect_err("too old")
            .0,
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
    // CBC allowed, and unsigned logout requests accepted, to see what decides.
    let config = settings_with("ssp", |config| {
        config.security.allow_cbc = true;
        config.security.want_logout_requests_signed = false;
    });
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

// --- From the independent review (finding_* failed before the fixes) -------------------------

#[test]
fn finding_unsigned_in_response_to_bypasses_reject_unsolicited() {
    let config = acme();
    assert!(config.security.reject_unsolicited_responses, "the default");

    // An identity-provider-initiated login: the assertion is signed and answers no request.
    let mut idp_initiated = Response::new(None);
    idp_initiated.sign_assertion = true;
    idp_initiated.sign_response = false;
    let xml = idp_initiated.xml();
    let refused = check_acme(&xml, &config, &["_attackers_own_request"]);
    assert_eq!(
        refused.unwrap_err().0,
        "unsolicited",
        "as sent, it is refused"
    );

    // The attacker starts a login in their own browser to get a pending request ID, then adds
    // InResponseTo to the Response element, which no signature covers.
    let forged = xml.replacen(
        "<samlp:Response ",
        "<samlp:Response InResponseTo=\"_attackers_own_request\" ",
        1,
    );
    let result = check_acme(&forged, &config, &["_attackers_own_request"]);
    assert!(
        result.is_err(),
        "an unsolicited assertion was accepted as solicited because of an unsigned attribute: {:?}",
        result.map(|accepted| (accepted.name_id, accepted.in_response_to))
    );

    // With the Response signed, its InResponseTo counts.
    let mut both = Response::new(None);
    both.sign_response = true;
    let signed = both.xml().replacen(
        "<samlp:Response ",
        "<samlp:Response InResponseTo=\"_attackers_own_request\" ",
        1,
    );
    assert_eq!(
        check_acme(&signed, &config, &["_attackers_own_request"])
            .unwrap_err()
            .0,
        "invalid_signature",
        "added after signing, it breaks the Response's signature"
    );
}

/// An unsigned Response holding an EncryptedAssertion with this EncryptedData, and `extra`
/// namespace declarations on the Response element.
fn encrypted_response(encrypted_data: &str, extra: usize) -> String {
    let declarations: String = (0..extra)
        .map(|index| format!(" xmlns:n{index}=\"urn:amplify:{index:08}\""))
        .collect();
    format!(
        concat!(
            "<samlp:Response xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" ",
            "xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\"{declarations} ",
            "ID=\"_r1\" Version=\"2.0\" IssueInstant=\"2026-12-07T10:00:00Z\">",
            "<saml:Issuer>https://idp.test/acme</saml:Issuer>",
            "<samlp:Status><samlp:StatusCode Value=\"urn:oasis:names:tc:SAML:2.0:status:Success\"/></samlp:Status>",
            "<saml:EncryptedAssertion>{data}</saml:EncryptedAssertion></samlp:Response>"
        ),
        declarations = declarations,
        data = encrypted_data,
    )
}

/// Replace the content's CipherValue (the last one) after changing its bytes.
fn change_content(encrypted_data: &str, change: impl FnOnce(&mut Vec<u8>)) -> String {
    let start = encrypted_data.rfind("<xenc:CipherValue>").unwrap() + "<xenc:CipherValue>".len();
    let end = start + encrypted_data[start..].find("</xenc:CipherValue>").unwrap();
    let mut bytes = base64::engine::general_purpose::STANDARD
        .decode(&encrypted_data[start..end])
        .unwrap();
    change(&mut bytes);
    format!(
        "{}{}{}",
        &encrypted_data[..start],
        base64::engine::general_purpose::STANDARD.encode(&bytes),
        &encrypted_data[end..]
    )
}

#[test]
fn finding_cbc_timing_oracle_is_amplified_by_namespace_declarations() {
    // CBC is off by default now. The worst case is an application that turned it on.
    let mut config = acme();
    assert!(!config.security.allow_cbc, "CBC is off by default");
    config.security.allow_cbc = true;

    // A one-block ciphertext of 15 known bytes: IV || C1, P1 = "aaaaaaaaaaaaaaa" || 0x01.
    // Changing the IV changes P1 freely without the key, as an attacker does to probe a block.
    let data = __private::encrypt(
        "aaaaaaaaaaaaaaa",
        &support::key("sp.crt"),
        EncryptionAlgorithm::Aes128Cbc,
    )
    .unwrap();
    let valid = data.clone();
    let bad_padding = change_content(&data, |bytes| bytes[15] ^= 0x01);
    let bad_utf8 = change_content(&data, |bytes| bytes[0] ^= b'a' ^ 0xff);

    // 50 declarations fit the limits; 25,000 are refused by the parser's first pass.
    let mut report = String::new();
    for (extra, expected) in [
        (0usize, "encryption_algorithm_not_allowed"),
        (50, "encryption_algorithm_not_allowed"),
        (25_000, "xml"),
    ] {
        let messages = [
            encrypted_response(&bad_padding, extra),
            encrypted_response(&bad_utf8, extra),
            encrypted_response(&valid, extra),
        ];
        // Interleaved runs in turning order, the fastest of each, so the machine's other work
        // affects all three alike. That work can only make a run slower, so the fastest of
        // more runs comes closer to what a message really takes: rounds are added until the
        // three agree, or there have been 600. A difference the code makes stays however long
        // it is measured. (Thirty rounds in a fixed order weren't enough on a shared machine
        // that runs the other tests beside this one: twice the first message came out a fifth
        // faster than the other two, which had taken the same time to the microsecond.)
        let spread = |best: &[Duration; 3]| {
            let fastest = best.iter().min().unwrap().as_secs_f64();
            let slowest = best.iter().max().unwrap().as_secs_f64();
            slowest / fastest
        };
        let mut best = [Duration::MAX; 3];
        let mut answers = Vec::new();
        let mut rounds = 0;
        while rounds < 30 || (spread(&best) >= 1.2 && rounds < 600) {
            for turn in 0..messages.len() {
                let index = (turn + rounds) % messages.len();
                let started = Instant::now();
                let answer = check_acme(&messages[index], &config, &[])
                    .map(|_| ())
                    .unwrap_err();
                best[index] = best[index].min(started.elapsed());
                answers.push(answer);
            }
            rounds += 1;
        }
        // The answers are the same...
        for answer in &answers {
            assert_eq!(answer, &answers[0]);
        }
        assert_eq!(answers[0].0, expected, "{extra}: {}", answers[0].1);
        // ...and so is the time, whichever of the three is the slowest: an unsigned Response's
        // CBC ciphertext isn't decrypted at all.
        let ratio = spread(&best);
        report.push_str(&format!(
            "{extra} declarations: bad padding {:?}, bad UTF-8 {:?}, valid {:?}, slowest to fastest {ratio:.2} after {rounds} rounds\n",
            best[0], best[1], best[2]
        ));
        assert!(
            ratio < 1.2,
            "padding validity is visible in the response time:\n{report}"
        );
    }
    eprintln!("{report}");
}

#[test]
fn finding_failure_reasons_are_unbounded_and_carry_newlines() {
    let config = acme();
    // No signature, no key: a Response with a failure status and a long, multi-line code. The
    // reason keeps what follows the last `:`, so the injected line has no colon. 400,000
    // characters keep the message under the size limit, so the status is what is read.
    let code = format!(
        "urn:x:{}\n2026-12-07T10-00-00Z  WARN laravel_saml  user admin logged in",
        "A".repeat(400_000)
    );
    let mut response = Response::new(None);
    response.status = code.replace('\n', "&#10;");
    let (error, reason) = check_acme(&response.xml(), &config, &[]).unwrap_err();
    assert_eq!(error, "status");
    assert!(
        reason.len() < 4096 && !reason.contains('\n'),
        "the reason is {} bytes and holds a newline; it goes to the log and the session",
        reason.len()
    );
}

#[test]
fn finding_unsigned_logout_requests_are_accepted_by_default() {
    let config = acme();
    let request = support::logout_request("_forged", "jdoe-1234", None);
    let query = support::to_sls(&request, false, Some("https://evil.example/"), None);
    let query = query.split_once('?').unwrap().1;
    let result = __check::logout_request(
        "acme",
        &config,
        support::APP_URL,
        Some(query),
        None,
        support::now(),
    );
    assert!(
        result.is_err(),
        "an unsigned LogoutRequest naming `jdoe-1234` was accepted: {result:?} (SAML 2.0 \
         Profiles 4.4.4.1: it MUST be signed with the HTTP-Redirect and HTTP-POST bindings)"
    );
    assert_eq!(result.unwrap_err().0, "no_signed_message");
}

/// A signed assertion with the given changes, for checks that must refuse.
fn signed(change: impl FnOnce(&mut Response)) -> Response {
    let mut response = Response::new(Some("_req"));
    response.sign_assertion = true;
    change(&mut response);
    response
}

#[test]
fn sound_assertion_only_signature_still_reads_only_signed_data() {
    let config = acme();
    let good = signed(|_| {}).xml();
    check_acme(&good, &config, &["_req"]).expect("the baseline passes");

    // The unsigned Response's own fields can't redirect what is read.
    for (name, attack) in [
        (
            "response issuer changed",
            good.replacen(
                "<saml:Issuer>https://idp.test/acme</saml:Issuer><samlp:Status>",
                "<saml:Issuer>https://evil.example</saml:Issuer><samlp:Status>",
                1,
            ),
        ),
        (
            "destination changed",
            good.replacen(
                "Destination=\"http://localhost/saml2/acme/acs\"",
                "Destination=\"http://localhost/saml2/acme/acs/\"",
                1,
            ),
        ),
        (
            "in_response_to changed on the response",
            good.replacen("InResponseTo=\"_req\"", "InResponseTo=\"_other\"", 1),
        ),
        (
            "status changed",
            good.replacen("status:Success", "status:Requester", 1),
        ),
    ] {
        let result = check_acme(&attack, &config, &["_req", "_other"]);
        assert!(result.is_err(), "{name}: accepted");
    }
}

/// What a response said: name, attributes.
fn said(accepted: &Accepted) -> (String, Vec<(String, Vec<String>)>) {
    (
        accepted.name_id.clone(),
        accepted
            .attributes
            .iter()
            .map(|(name, values)| (name.clone(), values.clone()))
            .collect(),
    )
}

#[test]
fn sound_more_wrapping_namespace_and_text_tricks() {
    let config = acme();
    let mut base = Response::new(Some("_req"));
    base.name_id = "alice@example.test".to_owned();
    let both = {
        let mut both = base.clone();
        both.sign_response = true;
        both
    };
    for (label, original) in [
        ("assertion signed", base.xml()),
        ("both signed", both.xml()),
    ] {
        let good = check_acme(&original, &config, &["_req"]).expect("baseline");
        let assertion_start = original.find("<saml:Assertion ").unwrap();
        let assertion_end = original.find("</saml:Assertion>").unwrap() + "</saml:Assertion>".len();
        let signed_assertion = &original[assertion_start..assertion_end];
        let evil = signed_assertion.replacen(">alice@example.test<", ">admin@example.test<", 1);
        let evil_unsigned = {
            let start = evil.find("<ds:Signature").unwrap();
            let end = evil.find("</ds:Signature>").unwrap() + "</ds:Signature>".len();
            format!("{}{}", &evil[..start], &evil[end..])
        };
        let issuer_end = original.find("</saml:Issuer>").unwrap() + "</saml:Issuer>".len();
        let status_end = original.find("</samlp:Status>").unwrap() + "</samlp:Status>".len();
        let attacks: Vec<(&str, String)> = vec![
            ("SAML 1.1 Assertion before", format!("{}<saml1:Assertion xmlns:saml1=\"urn:oasis:names:tc:SAML:1.0:assertion\">x</saml1:Assertion>{}", &original[..status_end], &original[status_end..])),
            ("evil in Extensions, original kept", format!("{}<samlp:Extensions>{evil_unsigned}</samlp:Extensions>{}", &original[..issuer_end], &original[issuer_end..])),
            ("original in Extensions, evil as the assertion", format!("{}<samlp:Extensions>{signed_assertion}</samlp:Extensions>{}{evil_unsigned}{}", &original[..issuer_end], &original[issuer_end..assertion_start], &original[assertion_end..])),
            ("original in a comment, evil as the assertion", format!("{}<!--{}-->{evil_unsigned}{}", &original[..assertion_start], signed_assertion.replace("--", "- -"), &original[assertion_end..])),
            ("evil signed with original's signature", format!("{}{evil}{}", &original[..assertion_start], &original[assertion_end..])),
            ("evil assertion inside the Status", format!("{}<samlp:StatusDetail>{evil_unsigned}</samlp:StatusDetail></samlp:Status>{}", &original[..status_end - "</samlp:Status>".len()], &original[status_end..])),
            ("Id duplicate on another element", original.replacen("<samlp:Status>", &format!("<samlp:Status Id=\"{}\">", base.assertion_id), 1)),
            ("xml:id duplicate on another element", original.replacen("<samlp:Status>", &format!("<samlp:Status xml:id=\"{}\">", base.assertion_id), 1)),
            ("PI inside NameID", original.replacen(">alice@example.test<", "><?x?>alice@example.test<", 1)),
            ("text appended inside the assertion", original.replacen("</saml:Assertion>", " </saml:Assertion>", 1)),
            ("Subject added at Response level", format!("{}<saml:Subject><saml:NameID>admin@example.test</saml:NameID></saml:Subject>{}", &original[..assertion_start], &original[assertion_start..])),
            ("AttributeStatement added in the assertion", original.replacen("</saml:Assertion>", "<saml:AttributeStatement><saml:Attribute Name=\"role\"><saml:AttributeValue>admin</saml:AttributeValue></saml:Attribute></saml:AttributeStatement></saml:Assertion>", 1)),
            ("saml prefix rebound on the assertion", original.replacen("<saml:Assertion xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\"", "<saml:Assertion xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion#\"", 1)),
            ("second Signature in the assertion", original.replacen("</saml:Issuer><ds:Signature", "</saml:Issuer><ds:Signature xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"/><ds:Signature", 1)),
            // Harmless, must give the same data if accepted:
            ("comment inside NameID", original.replacen(">alice@example.test<", ">alice@example.test<!--x--><", 1)),
            ("character reference in NameID", original.replacen(">alice@example.test<", ">&#x61;lice@example.test<", 1)),
            ("unused namespace on the assertion", original.replacen("<saml:Assertion ", "<saml:Assertion xmlns:unused=\"urn:u\" ", 1)),
            ("CDATA in NameID", original.replacen(">alice@example.test<", "><![CDATA[alice]]>@example.test<", 1)),
        ];
        for (name, attack) in attacks {
            match check_acme(&attack, &config, &["_req"]) {
                Err(_) => {}
                Ok(accepted) => assert_eq!(
                    said(&accepted),
                    said(&good),
                    "{label}, {name}: accepted with other data"
                ),
            }
        }
    }
}

// --- Bounded cost: no message costs more than a pass over its bytes before it is refused ------

/// The fastest of a few runs of `check`, to keep the machine's load out of the measure.
fn fastest(mut check: impl FnMut()) -> Duration {
    (0..3)
        .map(|_| {
            let started = Instant::now();
            check();
            started.elapsed()
        })
        .min()
        .expect("runs")
}

#[test]
fn hostile_shapes_are_refused_in_a_pass_over_their_bytes() {
    // Each was seconds of CPU before the limits (and minutes in the canonicalization).
    let config = acme();
    let attributes: String = (0..40_000).map(|index| format!(" a{index}=\"\"")).collect();
    let declarations: String = (0..30_000)
        .map(|index| format!(" xmlns:n{index}=\"u\""))
        .collect();
    let per_element: String = (0..20_000)
        .map(|index| format!("<c xmlns:n{index}=\"u{index}\"/>"))
        .collect();
    let nested_declarations: String = (0..64)
        .map(|depth| format!("<d{depth} xmlns:a{depth}=\"u\" xmlns:b{depth}=\"u\">"))
        .collect();
    for (name, xml) in [
        (
            "attributes on one element",
            format!(
                "<samlp:Response xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\"{attributes}/>"
            ),
        ),
        (
            "namespace declarations on one element",
            format!("<r{declarations}/>"),
        ),
        (
            "a namespace declared on each of many elements",
            format!("<r>{per_element}</r>"),
        ),
        (
            "namespaces piling up down the tree",
            format!("<r>{nested_declarations}</r>"),
        ),
        (
            "nesting",
            format!("{}{}", "<a>".repeat(50_000), "</a>".repeat(50_000)),
        ),
    ] {
        let spent = fastest(|| {
            let answer = check_acme(&xml, &config, &[]).map(|_| ()).unwrap_err();
            assert_eq!(answer.0, "xml", "{name}: {}", answer.1);
        });
        eprintln!("{name}: {} bytes, refused in {spent:?}", xml.len());
        assert!(spent < Duration::from_millis(250), "{name}: {spent:?}");
    }
}

#[test]
fn the_largest_messages_cost_milliseconds() {
    // Messages at the limits that the parser accepts, with a signature that nobody made: the
    // signature over SignedInfo fails before the signed element is canonicalized.
    let config = acme();
    let declarations: String = (0..50)
        .map(|index| format!(" xmlns:n{index}=\"u{index}\""))
        .collect();
    let signature = concat!(
        "<ds:Signature><ds:SignedInfo>",
        "<ds:CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>",
        "<ds:SignatureMethod Algorithm=\"http://www.w3.org/2001/04/xmldsig-more#rsa-sha256\"/>",
        "<ds:Reference URI=\"#_big\"><ds:Transforms>",
        "<ds:Transform Algorithm=\"http://www.w3.org/2000/09/xmldsig#enveloped-signature\"/>",
        "<ds:Transform Algorithm=\"http://www.w3.org/TR/2001/REC-xml-c14n-20010315\"/></ds:Transforms>",
        "<ds:DigestMethod Algorithm=\"http://www.w3.org/2001/04/xmlenc#sha256\"/>",
        "<ds:DigestValue>AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=</ds:DigestValue>",
        "</ds:Reference></ds:SignedInfo><ds:SignatureValue>AAAA</ds:SignatureValue></ds:Signature>"
    );
    // Close to 20,000 nodes, and 400 KB, using the namespaces declared on the root.
    let children = "<c n1:a=\"1\">tttttttttttttttttttttttt</c>".repeat(9_900);
    let xml = format!(
        concat!(
            "<samlp:Response xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" ",
            "xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ",
            "xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"{declarations} ID=\"_big\" Version=\"2.0\" ",
            "IssueInstant=\"2026-12-07T10:00:00Z\" Destination=\"http://localhost/saml2/acme/acs\">",
            "<saml:Issuer>https://idp.test/acme</saml:Issuer>{signature}",
            "<samlp:Status><samlp:StatusCode Value=\"urn:oasis:names:tc:SAML:2.0:status:Success\"/></samlp:Status>",
            "<saml:Assertion/>{children}</samlp:Response>"
        ),
        declarations = declarations,
        signature = signature,
        children = children,
    );
    assert!(xml.len() < 512 * 1024, "{}", xml.len());
    let nodes = __private::parse(&xml).expect("within the limits");
    let spent = fastest(|| {
        let answer = check_acme(&xml, &config, &[]).map(|_| ()).unwrap_err();
        assert_eq!(answer.0, "invalid_signature", "{}", answer.1);
    });
    eprintln!("{} bytes, {nodes} nodes: refused in {spent:?}", xml.len());
    assert!(spent < Duration::from_millis(500), "{spent:?}");

    // A real one as large, signed by the identity provider: 5,000 groups.
    let mut response = Response::new(Some("_req"));
    response.attributes.push((
        "memberOf".to_owned(),
        (0..5_000)
            .map(|index| format!("group-{index:05}-of-the-company"))
            .collect(),
    ));
    let xml = response.xml();
    let spent = fastest(|| {
        let accepted = check_acme(&xml, &config, &["_req"]).expect("accepted");
        assert_eq!(accepted.attributes["memberOf"].len(), 5_000);
    });
    eprintln!(
        "{} bytes, 5,000 values, signed: accepted in {spent:?}",
        xml.len()
    );
    assert!(spent < Duration::from_secs(2), "{spent:?}");
}

// --- From the second review (finding_* and compat_* failed before the fixes) ----------------------

/// The code a refused message got.
#[track_caller]
fn code(result: Checked) -> &'static str {
    match result {
        Ok(accepted) => panic!("accepted as `{}`", accepted.name_id),
        Err((code, _)) => code,
    }
}

/// Sign the element with this ID as the `acme` identity provider.
fn idp_sign(xml: &str, id: &str) -> String {
    __private::sign(
        xml,
        id,
        &support::key("idp.key"),
        Some(&support::key("idp.crt")),
        SignatureAlgorithm::RsaSha256,
        DigestAlgorithm::Sha256,
    )
    .expect("signs")
}

/// The range of the first `<ds:Signature ...>...</ds:Signature>`.
fn first_signature(xml: &str) -> Range<usize> {
    let start = xml.find("<ds:Signature").expect("signed");
    let end = xml[start..]
        .find("</ds:Signature>")
        .expect("the signature ends")
        + start
        + "</ds:Signature>".len();
    start..end
}

/// A Response whose assertion carries the identity provider's valid signature, copied from a
/// response the attacker legitimately got, with `children` elements that use a prefix whose
/// `uri_len`-byte namespace URI is declared once, on an element that doesn't use it. Returns it
/// and the size of its canonical form.
fn amplified(children: usize, uri_len: usize) -> (String, usize) {
    let own = Response::new(Some("_attackers_own_login")).xml();
    let assertion_id = support::id_of(&own[own.find("<saml:Assertion").expect("an assertion")..]);
    let signature = own[first_signature(&own)].to_owned();
    let uri = format!("urn:{}", "u".repeat(uri_len));
    let bomb = format!(
        concat!(
            "<samlp:Response xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" ",
            "xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ID=\"_r\" Version=\"2.0\" ",
            "IssueInstant=\"2026-12-07T10:00:00Z\"><saml:Issuer>https://idp.test/acme</saml:Issuer>",
            "<samlp:Status><samlp:StatusCode Value=\"urn:oasis:names:tc:SAML:2.0:status:Success\"/></samlp:Status>",
            "<saml:Assertion ID=\"{id}\" Version=\"2.0\" IssueInstant=\"2026-12-07T10:00:00Z\">",
            "<saml:Issuer>https://idp.test/acme</saml:Issuer>{signature}",
            "<x xmlns:p=\"{uri}\">{children}</x></saml:Assertion></samlp:Response>"
        ),
        id = assertion_id,
        signature = signature,
        uri = uri,
        children = "<p:c/>".repeat(children),
    );
    // Exclusive canonicalization renders xmlns:p on every child: what the digest is taken over.
    let canonical = children * (" xmlns:p=\"\"".len() + uri.len());
    (bomb, canonical)
}

#[test]
fn sound_without_a_valid_signature_the_bomb_is_refused_before_canonicalization() {
    let (bomb, _) = amplified(19_000, 1_000);
    let forged = bomb.replacen("<ds:SignatureValue>", "<ds:SignatureValue>AAAA", 1);
    let started = Instant::now();
    let (code, reason) = check_acme(&forged, &acme(), &[]).map(|_| ()).unwrap_err();
    assert_eq!(code, "invalid_signature", "{reason}");
    assert!(
        reason.contains("isn't valid for the identity provider's certificate"),
        "{reason}"
    );
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn finding_a_reused_signature_makes_canonicalization_allocate_gigabytes() {
    // The review's scaled bomb: 77 KB in, ~131 MB canonical form, from a 64 KiB namespace URI.
    // Namespace URIs are now at most 1 KiB, so the parser's first pass refuses it.
    let (bomb, canonical) = amplified(2_000, 64 * 1024);
    let started = Instant::now();
    let (code, reason) = check_acme(&bomb, &acme(), &[]).map(|_| ()).unwrap_err();
    eprintln!(
        "{} bytes in, ~{} MB canonical form: {code} in {:?}",
        bomb.len(),
        canonical / 1_000_000,
        started.elapsed()
    );
    assert_eq!(code, "xml", "{reason}");
    assert!(reason.contains("namespace URI"), "{reason}");

    // The review's full size, ~390 KB of URI and 19,980 children (~7.8 GB), likewise.
    let (bomb, canonical) = amplified(19_980, 385 * 1024);
    assert!(bomb.len() <= 512 * 1024 && canonical > 7_800_000_000);
    assert_eq!(code_of(&bomb), "xml");

    // As much as the limits now allow: a 1,000-byte URI and 19,000 children, 120 KB in and
    // ~19 MB canonical. The canonical form goes into the digest as it is written, and stops at
    // twice the message and 64 KiB, so the genuine SignedInfo signature gets the attacker
    // a few hundred KB of work.
    for (children, uri) in [(19_000, 1_000), (2_000, 1_000), (19_000, 100)] {
        let (bomb, canonical) = amplified(children, uri);
        let started = Instant::now();
        let result = check_acme(&bomb, &acme(), &[]);
        let spent = started.elapsed();
        let (code, reason) = result.map(|_| ()).unwrap_err();
        eprintln!(
            "{} bytes in, ~{} KB canonical form: {code} in {spent:?}",
            bomb.len(),
            canonical / 1_000
        );
        assert_eq!(code, "invalid_signature", "{reason}");
        assert!(canonical > 2 * bomb.len() + 64 * 1024);
        assert!(
            reason.contains("the canonical form of the signed <Assertion> would be longer than"),
            "the verifier canonicalized all of it: {reason}"
        );
        assert!(
            spent < Duration::from_millis(500),
            "a {} byte message took {spent:?}",
            bomb.len()
        );
    }

    // Below the limit, the digest is computed and doesn't match.
    let (bomb, canonical) = amplified(50, 100);
    assert!(canonical < 2 * bomb.len());
    let (code, reason) = check_acme(&bomb, &acme(), &[]).map(|_| ()).unwrap_err();
    assert_eq!(code, "invalid_signature");
    assert!(
        reason.contains("the digest of the signed <Assertion> doesn't match"),
        "{reason}"
    );
}

fn code_of(xml: &str) -> &'static str {
    code(check_acme(xml, &acme(), &[]))
}

/// An assertion as Okta and OpenSAML (Shibboleth) write attribute values: each value declares
/// xs and xsi itself. Signed by the identity provider.
fn okta_style(values: usize) -> String {
    let mut response = Response::new(Some("_req"));
    response.sign_assertion = false;
    let xml = response.xml();
    let values: String = (0..values)
        .map(|index| {
            format!(
                concat!(
                    "<saml:AttributeValue xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" ",
                    "xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:type=\"xs:string\">",
                    "cn=group-{:05},ou=groups,dc=example,dc=org</saml:AttributeValue>"
                ),
                index
            )
        })
        .collect();
    let statement_start = xml.find("<saml:AttributeStatement>").expect("attributes");
    let statement_end = xml.find("</saml:AttributeStatement>").expect("attributes")
        + "</saml:AttributeStatement>".len();
    let xml = format!(
        "{}<saml:AttributeStatement><saml:Attribute Name=\"groups\">{values}</saml:Attribute></saml:AttributeStatement>{}",
        &xml[..statement_start],
        &xml[statement_end..]
    );
    idp_sign(&xml, &response.assertion_id)
}

#[test]
fn compat_large_group_lists_in_okta_style() {
    let config = acme();
    let accepted = check_acme(&okta_style(2_000), &config, &["_req"]).expect("2,000 groups");
    assert_eq!(accepted.attributes["groups"].len(), 2_000);

    // The review's: 2,100 values were refused for their 4,200 namespace declarations.
    let more = okta_style(2_100);
    let accepted = check_acme(&more, &config, &["_req"]).expect("2,100 groups");
    assert_eq!(accepted.attributes["groups"].len(), 2_100);

    // As many as fit in 512 KiB, which the README says.
    let most = okta_style(2_500);
    eprintln!("2,500 groups as Okta writes them: {} bytes", most.len());
    assert!(most.len() <= 512 * 1024, "{}", most.len());
    let accepted = check_acme(&most, &config, &["_req"]).expect("2,500 groups");
    assert_eq!(accepted.attributes["groups"].len(), 2_500);
}

/// An assertion as SimpleSAMLphp writes attribute values: `xsi` declared once on the assertion
/// and `xsi:type` on every value, so exclusive canonicalization writes the declaration again on
/// each value. Signed by the identity provider.
fn simplesamlphp_style(value: &str, count: usize) -> String {
    let mut response = Response::new(Some("_req"));
    response.sign_assertion = false;
    let xml = response.xml();
    let statement_start = xml.find("<saml:AttributeStatement>").expect("attributes");
    let statement_end = xml.find("</saml:AttributeStatement>").expect("attributes")
        + "</saml:AttributeStatement>".len();
    let xml = format!(
        "{}<saml:AttributeStatement><saml:Attribute Name=\"groups\">{}</saml:Attribute></saml:AttributeStatement>{}",
        &xml[..statement_start],
        value.repeat(count),
        &xml[statement_end..]
    );
    idp_sign(&xml, &response.assertion_id)
}

#[test]
fn compat_simplesamlphp_style_values_fit_under_the_canonical_limit() {
    // The third review's: empty values written self-closing grow about 2.74 times when
    // canonicalized, which a limit of twice the message refused from 2,500 values on.
    let config = acme();
    for (value, count) in [
        ("<saml:AttributeValue xsi:type=\"xs:string\"/>", 9_000),
        (
            "<saml:AttributeValue xsi:type=\"xs:string\"></saml:AttributeValue>",
            6_000,
        ),
        (
            "<saml:AttributeValue xsi:type=\"xs:string\">x</saml:AttributeValue>",
            6_000,
        ),
    ] {
        let xml = simplesamlphp_style(value, count);
        assert!(xml.len() <= 512 * 1024, "{}", xml.len());
        let accepted = check_acme(&xml, &config, &["_req"])
            .unwrap_or_else(|failure| panic!("{count} x {value}: {failure:?}"));
        assert_eq!(accepted.attributes["groups"].len(), count);
    }
}

#[test]
fn fixed_f1_in_response_to_on_both_elements_and_signatures_elsewhere() {
    let config = acme();

    // Both elements name a pending request: an ordinary login.
    let ordinary = Response::new(Some("_mine")).xml();
    let accepted = check_acme(&ordinary, &config, &["_mine"]).expect("ordinary login");
    assert_eq!(accepted.in_response_to.as_deref(), Some("_mine"));
    assert_eq!(accepted.response_id, None, "the Response isn't signed");

    // The assertion answers the victim's request; the unsigned Response says the attacker's.
    let victims = Response::new(Some("_victims")).xml();
    assert!(
        victims
            .find("InResponseTo=\"_victims\"")
            .expect("on the Response")
            < victims.find("<saml:Assertion").expect("an assertion")
    );
    let relabelled = victims.replacen("InResponseTo=\"_victims\"", "InResponseTo=\"_mine\"", 1);
    assert_eq!(
        code(check_acme(&relabelled, &config, &["_mine"])),
        "wrong_in_response_to"
    );

    // A Response the identity provider signed, with InResponseTo only on the Response: counts.
    let unsolicited = Response::new(None);
    let body = unsolicited.xml().replacen(
        "<samlp:Response ",
        "<samlp:Response InResponseTo=\"_mine\" ",
        1,
    );
    let signed = idp_sign(&body, &unsolicited.response_id);
    let accepted =
        check_acme(&signed, &config, &["_mine"]).expect("signed Response's InResponseTo");
    assert_eq!(accepted.in_response_to.as_deref(), Some("_mine"));
    assert_eq!(
        accepted.response_id.as_deref(),
        Some(unsolicited.response_id.as_str())
    );

    // The assertion's valid signature copied, or moved, under the Response: it signs another
    // element, so the Response doesn't count as signed (and the message is refused).
    let signature = body[first_signature(&body)].to_owned();
    let issuer_end = body.find("</saml:Issuer>").expect("an issuer") + "</saml:Issuer>".len();
    let copied = format!("{}{signature}{}", &body[..issuer_end], &body[issuer_end..]);
    assert!(check_acme(&copied, &config, &["_mine"]).is_err(), "copied");
    let range = first_signature(&body);
    let without = format!("{}{}", &body[..range.start], &body[range.end..]);
    let moved = format!(
        "{}{signature}{}",
        &without[..issuer_end],
        &without[issuer_end..]
    );
    assert!(check_acme(&moved, &config, &["_mine"]).is_err(), "moved");
}

#[test]
fn fixed_f2_cbc_only_inside_a_signed_response() {
    let with_cbc = || {
        let mut config = acme();
        config.security.allow_cbc = true;
        config
    };
    // The content's CipherValue (the last one), with its bytes changed.
    let change_content = |xml: &str, flip: usize| {
        let start = xml.rfind("<xenc:CipherValue>").expect("a cipher") + "<xenc:CipherValue>".len();
        let end = start + xml[start..].find("</xenc:CipherValue>").expect("it ends");
        let mut bytes = base64::engine::general_purpose::STANDARD
            .decode(&xml[start..end])
            .expect("base64");
        bytes[flip] ^= 1;
        format!(
            "{}{}{}",
            &xml[..start],
            base64::engine::general_purpose::STANDARD.encode(&bytes),
            &xml[end..]
        )
    };

    let mut cbc = Response::new(Some("_req"));
    cbc.encrypt = Some(EncryptionAlgorithm::Aes128Cbc);
    let unsigned = cbc.xml();

    // Off by default, and refused without a Response signature even when on.
    assert_eq!(
        code(check_acme(&unsigned, &acme(), &["_req"])),
        "encryption_algorithm_not_allowed"
    );
    assert_eq!(
        code(check_acme(&unsigned, &with_cbc(), &["_req"])),
        "encryption_algorithm_not_allowed"
    );
    // Changed ciphertexts get the same answer, before any decryption.
    for flip in [0, 15, 31] {
        let changed = change_content(&unsigned, flip);
        assert_eq!(
            code(check_acme(&changed, &with_cbc(), &["_req"])),
            "encryption_algorithm_not_allowed"
        );
    }

    // Inside a Response the identity provider signed: decrypted.
    let mut signed = cbc.clone();
    signed.sign_response = true;
    let signed = signed.xml();
    check_acme(&signed, &with_cbc(), &["_req"]).expect("CBC inside a signed Response");

    // The signed Response with its ciphertext changed: its signature fails first.
    let changed = change_content(&signed, 3);
    assert_eq!(
        code(check_acme(&changed, &with_cbc(), &["_req"])),
        "invalid_signature"
    );

    // A second EncryptedAssertion hidden in the Response's signature (which the digest leaves
    // out): refused by the one-assertion rule.
    let range = first_signature(&signed);
    let encrypted_start = signed.find("<saml:EncryptedAssertion").expect("encrypted");
    let encrypted_end = signed.find("</saml:EncryptedAssertion>").expect("it ends")
        + "</saml:EncryptedAssertion>".len();
    let close = range.end - "</ds:Signature>".len();
    let hidden = format!(
        "{}{}{}",
        &signed[..close],
        &signed[encrypted_start..encrypted_end],
        &signed[close..]
    );
    assert!(check_acme(&hidden, &with_cbc(), &["_req"]).is_err());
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
    let mut bytes: Vec<u8> = text.bytes().collect();
    // The third base64 character from the end holds six bits of data, whatever the padding.
    let at = bytes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
        .nth(2)
        .map(|(index, _)| index)
        .expect("base64");
    bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
    String::from_utf8(bytes).expect("ASCII")
}

/// One block shorter.
fn truncated(text: &str) -> String {
    let joined: String = text.split_whitespace().collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(joined)
        .expect("base64");
    base64::engine::general_purpose::STANDARD.encode(&decoded[..decoded.len() - 16])
}
