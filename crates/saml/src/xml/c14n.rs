//! Canonical XML 1.0 and Exclusive XML Canonicalization 1.0, over a subtree of a parsed
//! document, for signature references and `SignedInfo`.
//!
//! The node-set is always a whole element (or the whole document) minus, optionally, one
//! element and everything under it: the `Signature` that the enveloped-signature transform
//! removes. The walk keeps its own stack, so deep documents can't overflow the call stack.
//!
//! What a message's canonical form costs is bounded. Exclusive canonicalization writes a
//! namespace declaration again on every element that uses its prefix when no element above it
//! in the output declared it, so one long URI declared once and many small elements that use it
//! make the output thousands of times larger than the message. A signature over SignedInfo
//! doesn't stop that: a genuine one, copied from another message, verifies whatever element now
//! carries its ID. So a verifier gives the output a limit, four times the message and 64 KiB,
//! which signed SAML messages stay under, and stops there; and the digest of a reference is taken as the
//! output is written, so the output is never held whole.

use std::borrow::Cow;
use std::collections::HashMap;

use roxmltree::{Document, Node, NodeId, NodeType};

use super::{NS_XML, prefix};
use crate::crypto::{DigestAlgorithm, Hasher};

/// The algorithm URIs this module implements.
pub(crate) const EXCLUSIVE: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
pub(crate) const EXCLUSIVE_WITH_COMMENTS: &str =
    "http://www.w3.org/2001/10/xml-exc-c14n#WithComments";
pub(crate) const INCLUSIVE: &str = "http://www.w3.org/TR/2001/REC-xml-c14n-20010315";
pub(crate) const INCLUSIVE_WITH_COMMENTS: &str =
    "http://www.w3.org/TR/2001/REC-xml-c14n-20010315#WithComments";

/// How many times its own size a message's canonical form may be. Real messages grow: an
/// identity provider that declares `xsi` once and writes `xsi:type` on every empty value, as
/// SimpleSAMLphp does, comes to under three times.
pub(crate) const LIMIT_FACTOR: usize = 4;

/// The output a verifier allows beyond [`LIMIT_FACTOR`] times the message's size: room for the
/// namespace declarations that canonicalization copies onto the first element.
pub(crate) const LIMIT_MARGIN: usize = 64 * 1024;

/// How much output is kept before it goes into the digest.
const CHUNK: usize = 64 * 1024;

/// The most canonical output a verifier accepts from a message: four times its size and 64 KiB.
pub(crate) fn limit_for(document: &Document<'_>) -> usize {
    document
        .input_text()
        .len()
        .saturating_mul(LIMIT_FACTOR)
        .saturating_add(LIMIT_MARGIN)
}

/// The canonical output would be longer than its limit, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooLarge {
    pub(crate) limit: usize,
}

/// How to canonicalize.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Method {
    pub(crate) exclusive: bool,
    pub(crate) comments: bool,
    /// For the exclusive method: the `InclusiveNamespaces PrefixList`, with `#default` read as
    /// the empty prefix, sorted and without repeats.
    pub(crate) inclusive_prefixes: Vec<String>,
}

impl Method {
    /// The method of an algorithm URI.
    pub(crate) fn from_uri(uri: &str) -> Option<Self> {
        let (exclusive, comments) = match uri {
            EXCLUSIVE => (true, false),
            EXCLUSIVE_WITH_COMMENTS => (true, true),
            INCLUSIVE => (false, false),
            INCLUSIVE_WITH_COMMENTS => (false, true),
            _ => return None,
        };
        Some(Self {
            exclusive,
            comments,
            inclusive_prefixes: Vec::new(),
        })
    }

    /// Exclusive canonicalization without comments, the one this crate signs with.
    pub(crate) fn exclusive() -> Self {
        Self {
            exclusive: true,
            comments: false,
            inclusive_prefixes: Vec::new(),
        }
    }

    /// Read a `PrefixList`.
    pub(crate) fn with_prefix_list(mut self, list: &str) -> Self {
        self.inclusive_prefixes = list
            .split_ascii_whitespace()
            .map(|prefix| {
                if prefix == "#default" {
                    String::new()
                } else {
                    prefix.to_owned()
                }
            })
            .collect();
        self.inclusive_prefixes.sort_unstable();
        self.inclusive_prefixes.dedup();
        self
    }
}

/// Where the canonical output goes: kept, or fed to a digest a chunk at a time, and never past
/// its limit. Once the limit is passed, it takes nothing more and the walk stops.
struct Writer<'h> {
    buffer: String,
    written: usize,
    limit: usize,
    over: bool,
    hasher: Option<&'h mut Hasher>,
}

impl<'h> Writer<'h> {
    fn new(limit: usize, hasher: Option<&'h mut Hasher>) -> Self {
        Self {
            buffer: String::new(),
            written: 0,
            limit,
            over: false,
            hasher,
        }
    }

    fn push_str(&mut self, text: &str) {
        if self.over {
            return;
        }
        if text.len() > self.limit - self.written {
            self.over = true;
            return;
        }
        self.written += text.len();
        self.buffer.push_str(text);
        if self.buffer.len() >= CHUNK
            && let Some(hasher) = self.hasher.as_deref_mut()
        {
            hasher.update(self.buffer.as_bytes());
            self.buffer.clear();
        }
    }

    fn push(&mut self, character: char) {
        self.push_str(character.encode_utf8(&mut [0; 4]));
    }

    fn checked(&self) -> Result<(), TooLarge> {
        if self.over {
            Err(TooLarge { limit: self.limit })
        } else {
            Ok(())
        }
    }

    /// What is left in memory: the whole output when no digest takes it.
    fn finish(mut self) -> Result<String, TooLarge> {
        self.checked()?;
        if let Some(hasher) = self.hasher.as_deref_mut() {
            hasher.update(self.buffer.as_bytes());
            self.buffer.clear();
        }
        Ok(self.buffer)
    }
}

/// Canonicalize `apex` (an element, or the document's root node) without `exclude` and its
/// descendants, with no limit: for the application's own XML.
pub(crate) fn canonicalize(
    apex: Node<'_, '_>,
    exclude: Option<NodeId>,
    method: &Method,
) -> Vec<u8> {
    canonicalize_within(apex, exclude, method, usize::MAX).expect("there is no limit")
}

/// Canonicalize, refusing an output longer than `limit` bytes.
pub(crate) fn canonicalize_within(
    apex: Node<'_, '_>,
    exclude: Option<NodeId>,
    method: &Method,
    limit: usize,
) -> Result<Vec<u8>, TooLarge> {
    let mut output = Writer::new(limit, None);
    write(apex, exclude, method, &mut output)?;
    output.finish().map(String::into_bytes)
}

/// The digest of the canonical form, taken as it is written, refusing an output longer than
/// `limit` bytes. At most a chunk of the output is in memory at a time.
pub(crate) fn digest(
    apex: Node<'_, '_>,
    exclude: Option<NodeId>,
    method: &Method,
    algorithm: DigestAlgorithm,
    limit: usize,
) -> Result<Vec<u8>, TooLarge> {
    let mut hasher = algorithm.hasher();
    let mut output = Writer::new(limit, Some(&mut hasher));
    write(apex, exclude, method, &mut output)?;
    output.finish()?;
    Ok(hasher.finish())
}

fn write(
    apex: Node<'_, '_>,
    exclude: Option<NodeId>,
    method: &Method,
    output: &mut Writer<'_>,
) -> Result<(), TooLarge> {
    if apex.node_type() != NodeType::Root {
        return walk(apex, exclude, method, output);
    }
    let mut seen_element = false;
    for child in apex.children() {
        match child.node_type() {
            NodeType::Element => {
                walk(child, exclude, method, output)?;
                seen_element = true;
            }
            NodeType::PI if child.pi().is_some() => {
                if seen_element {
                    output.push('\n');
                }
                push_pi(child, output);
                if !seen_element {
                    output.push('\n');
                }
            }
            NodeType::Comment if method.comments => {
                if seen_element {
                    output.push('\n');
                }
                push_comment(child, output);
                if !seen_element {
                    output.push('\n');
                }
            }
            _ => {}
        }
        output.checked()?;
    }
    Ok(())
}

/// The namespace state of the walk, kept as a stack per prefix (`""` for the default
/// namespace) so that an element costs work only for the declarations it makes itself.
#[derive(Default)]
struct Namespaces<'a> {
    /// The bindings in scope: the apex's, then each open element's own changes.
    in_scope: HashMap<&'a str, Vec<&'a str>>,
    /// The declarations the output has made on the open elements.
    rendered: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Namespaces<'a> {
    fn scope(&self, prefix: &str) -> Option<&'a str> {
        self.in_scope
            .get(prefix)
            .and_then(|uris| uris.last().copied())
    }

    fn rendered(&self, prefix: &str) -> Option<&'a str> {
        self.rendered
            .get(prefix)
            .and_then(|uris| uris.last().copied())
    }
}

/// What an element pushed, to pop when it closes.
struct Pushed<'a> {
    in_scope: Vec<&'a str>,
    rendered: Vec<&'a str>,
}

enum Step<'a, 'input> {
    Open(Node<'a, 'input>),
    Close(&'input str, Pushed<'a>),
}

fn walk<'a, 'input>(
    apex: Node<'a, 'input>,
    exclude: Option<NodeId>,
    method: &Method,
    output: &mut Writer<'_>,
) -> Result<(), TooLarge> {
    let mut namespaces = Namespaces::default();
    let mut stack = vec![Step::Open(apex)];

    while let Some(step) = stack.pop() {
        match step {
            Step::Close(qname, pushed) => {
                output.push_str("</");
                output.push_str(qname);
                output.push('>');
                for prefix in pushed.in_scope {
                    if let Some(uris) = namespaces.in_scope.get_mut(prefix) {
                        uris.pop();
                    }
                }
                for prefix in pushed.rendered {
                    if let Some(uris) = namespaces.rendered.get_mut(prefix) {
                        uris.pop();
                    }
                }
            }
            Step::Open(node) => match node.node_type() {
                NodeType::Element => {
                    if Some(node.id()) == exclude {
                        continue;
                    }
                    let pushed = open_element(node, node == apex, &mut namespaces, method, output);
                    stack.push(Step::Close(super::qname(node), pushed));
                    let first = stack.len();
                    stack.extend(node.children().map(Step::Open));
                    stack[first..].reverse();
                }
                NodeType::Text => push_text(node.text().unwrap_or_default(), output),
                NodeType::Comment if method.comments => push_comment(node, output),
                NodeType::PI => push_pi(node, output),
                _ => {}
            },
        }
        output.checked()?;
    }
    Ok(())
}

/// The namespace bindings that `node` changes from its parent's, with the default namespace as
/// `""` and an undeclared default namespace as the URI `""`. For the apex, every binding in
/// scope. Elements whose start tag declares nothing cost nothing here.
fn own_bindings<'a>(
    node: Node<'a, '_>,
    is_apex: bool,
    namespaces: &Namespaces<'a>,
) -> Vec<(&'a str, &'a str)> {
    let mut own = Vec::new();
    if !is_apex {
        let source = node.document().input_text();
        let tag = &source[node.range().start..super::start_tag_end(node)];
        if !tag.contains("xmlns") {
            return own;
        }
    }
    let mut default = "";
    for namespace in node.namespaces() {
        let prefix = namespace.name().unwrap_or("");
        if prefix == "xml" {
            continue;
        }
        if prefix.is_empty() {
            default = namespace.uri();
            continue;
        }
        if is_apex || namespaces.scope(prefix) != Some(namespace.uri()) {
            own.push((prefix, namespace.uri()));
        }
    }
    if namespaces.scope("").unwrap_or("") != default {
        own.push(("", default));
    }
    own.sort_unstable();
    own
}

/// Write an element's start tag, and push its namespace changes and rendered declarations.
fn open_element<'a>(
    node: Node<'a, '_>,
    is_apex: bool,
    namespaces: &mut Namespaces<'a>,
    method: &Method,
    output: &mut Writer<'_>,
) -> Pushed<'a> {
    let own = own_bindings(node, is_apex, namespaces);
    let mut pushed = Pushed {
        in_scope: Vec::with_capacity(own.len()),
        rendered: Vec::new(),
    };
    for (prefix, uri) in &own {
        namespaces.in_scope.entry(prefix).or_default().push(uri);
        pushed.in_scope.push(prefix);
    }

    // The prefixes whose declarations may be rendered here: the visibly used ones and the
    // PrefixList's (exclusive), or the bindings this element changes (inclusive).
    let mut candidates: Vec<&str> = if method.exclusive {
        let mut used = vec![prefix(node)];
        for attribute in node.attributes() {
            let attribute_prefix = attribute_prefix(node, &attribute);
            if !attribute_prefix.is_empty() {
                used.push(attribute_prefix);
            }
        }
        for listed in &method.inclusive_prefixes {
            if listed.is_empty() || namespaces.scope(listed).is_some() {
                used.push(listed);
            }
        }
        used
    } else {
        own.iter().map(|(prefix, _)| *prefix).collect()
    };
    candidates.sort_unstable();
    candidates.dedup();

    output.push('<');
    output.push_str(super::qname(node));
    for candidate in candidates {
        if candidate == "xml" {
            continue;
        }
        let uri = namespaces.scope(candidate);
        if candidate.is_empty() {
            let uri = uri.unwrap_or("");
            if uri != namespaces.rendered("").unwrap_or("") {
                output.push_str(" xmlns=\"");
                push_attribute_value(uri, output);
                output.push('"');
                namespaces.rendered.entry("").or_default().push(uri);
                pushed.rendered.push("");
            }
        } else if let Some(uri) = uri
            && namespaces.rendered(candidate) != Some(uri)
        {
            output.push_str(" xmlns:");
            output.push_str(candidate);
            output.push_str("=\"");
            push_attribute_value(uri, output);
            output.push('"');
            // The candidate is a prefix in scope, so `in_scope` holds it as a key that lives
            // as long as the document.
            let key: &'a str = namespaces
                .in_scope
                .get_key_value(candidate)
                .map(|(key, _)| *key)
                .expect("in scope");
            namespaces.rendered.entry(key).or_default().push(uri);
            pushed.rendered.push(key);
        }
    }

    // Attributes, sorted by namespace URI and then local name.
    let mut attributes: Vec<(&str, &str, Cow<'_, str>, &str)> = node
        .attributes()
        .map(|attribute| {
            (
                attribute.namespace().unwrap_or(""),
                attribute.name(),
                Cow::Borrowed(attribute_qname(node, &attribute)),
                attribute.value(),
            )
        })
        .collect();

    // Canonical XML 1.0 copies the xml:* attributes of omitted ancestors onto the apex.
    if !method.exclusive && is_apex {
        for ancestor in node.ancestors().skip(1).filter(Node::is_element) {
            for attribute in ancestor.attributes() {
                if attribute.namespace() == Some(NS_XML)
                    && !attributes.iter().any(|(namespace, name, ..)| {
                        *namespace == NS_XML && *name == attribute.name()
                    })
                {
                    attributes.push((
                        NS_XML,
                        attribute.name(),
                        Cow::Owned(format!("xml:{}", attribute.name())),
                        attribute.value(),
                    ));
                }
            }
        }
    }
    attributes.sort_by(|left, right| (left.0, left.1).cmp(&(right.0, right.1)));

    for (_, _, qname, value) in &attributes {
        output.push(' ');
        output.push_str(qname);
        output.push_str("=\"");
        push_attribute_value(value, output);
        output.push('"');
    }
    output.push('>');

    pushed
}

/// An attribute's qualified name as written in the document.
fn attribute_qname<'input>(
    node: Node<'_, 'input>,
    attribute: &roxmltree::Attribute<'_, 'input>,
) -> &'input str {
    &node.document().input_text()[attribute.range_qname()]
}

fn attribute_prefix<'input>(
    node: Node<'_, 'input>,
    attribute: &roxmltree::Attribute<'_, 'input>,
) -> &'input str {
    attribute_qname(node, attribute)
        .split_once(':')
        .map_or("", |(prefix, _)| prefix)
}

/// Write `text` with the bytes `escape` names replaced, the runs between them at once.
fn push_escaped(text: &str, escape: fn(u8) -> Option<&'static str>, output: &mut Writer<'_>) {
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        // Every byte escaped is ASCII, so `index` is on a character boundary.
        if let Some(replacement) = escape(byte) {
            output.push_str(&text[start..index]);
            output.push_str(replacement);
            start = index + 1;
        }
    }
    output.push_str(&text[start..]);
}

fn push_text(text: &str, output: &mut Writer<'_>) {
    push_escaped(
        text,
        |byte| match byte {
            b'&' => Some("&amp;"),
            b'<' => Some("&lt;"),
            b'>' => Some("&gt;"),
            b'\r' => Some("&#xD;"),
            _ => None,
        },
        output,
    );
}

fn push_attribute_value(value: &str, output: &mut Writer<'_>) {
    push_escaped(
        value,
        |byte| match byte {
            b'&' => Some("&amp;"),
            b'<' => Some("&lt;"),
            b'"' => Some("&quot;"),
            b'\t' => Some("&#x9;"),
            b'\n' => Some("&#xA;"),
            b'\r' => Some("&#xD;"),
            _ => None,
        },
        output,
    );
}

fn push_comment(node: Node<'_, '_>, output: &mut Writer<'_>) {
    output.push_str("<!--");
    output.push_str(node.text().unwrap_or_default());
    output.push_str("-->");
}

fn push_pi(node: Node<'_, '_>, output: &mut Writer<'_>) {
    if let Some(pi) = node.pi() {
        output.push_str("<?");
        output.push_str(pi.target);
        if let Some(value) = pi.value.filter(|value| !value.is_empty()) {
            output.push(' ');
            output.push_str(value);
        }
        output.push_str("?>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    fn exclusive(xml: &str) -> String {
        let document = parse(xml).unwrap();
        String::from_utf8(canonicalize(
            document.root_element(),
            None,
            &Method::exclusive(),
        ))
        .unwrap()
    }

    fn inclusive(xml: &str) -> String {
        let document = parse(xml).unwrap();
        String::from_utf8(canonicalize(
            document.root_element(),
            None,
            &Method::from_uri(INCLUSIVE).unwrap(),
        ))
        .unwrap()
    }

    /// The outputs in `tests/fixtures/c14n` were made by libxml2 2.9.14, with `xmllint
    /// --exc-c14n` and `xmllint --c14n` (both keep comments), from a document of edge cases and
    /// from messages of SimpleSAMLphp and pysaml2.
    #[test]
    fn the_output_is_the_same_as_libxml2s() {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        for (input, name) in [
            ("c14n/tricky.xml", "tricky"),
            ("ssp/ssp-both.xml", "ssp-both"),
            ("ssp/ssp-both-logout-request.xml", "ssp-both-logout-request"),
            ("pysaml/fx-py-both.xml", "fx-py-both"),
        ] {
            let xml = std::fs::read_to_string(format!("{fixtures}/{input}")).unwrap();
            let document = parse(&xml).unwrap();
            for (exclusive, suffix) in [(true, "exc"), (false, "inc")] {
                let method = Method {
                    exclusive,
                    comments: true,
                    inclusive_prefixes: Vec::new(),
                };
                let expected =
                    std::fs::read_to_string(format!("{fixtures}/c14n/{name}.{suffix}.xml"))
                        .unwrap();
                let actual =
                    String::from_utf8(canonicalize(document.root(), None, &method)).unwrap();
                assert_eq!(actual, expected, "{name}, {suffix}");
            }
        }
    }

    #[test]
    fn many_namespaces_and_elements_cost_a_pass() {
        // The shape that took minutes when every element collected every namespace in scope:
        // as many declarations as the parser takes, then as many elements.
        let declared: String = (0..60)
            .map(|index| format!(" xmlns:n{index}=\"u{index}\""))
            .collect();
        let xml = format!(
            "<r ID=\"_x\"{declared}>{}</r>",
            "<c n1:a=\"1\"/>".repeat(19_000)
        );
        let document = parse(&xml).unwrap();
        for method in [Method::exclusive(), Method::from_uri(INCLUSIVE).unwrap()] {
            let started = std::time::Instant::now();
            let output = canonicalize(document.root_element(), None, &method);
            let spent = started.elapsed();
            assert!(output.len() > xml.len() / 2);
            assert!(
                spent < std::time::Duration::from_millis(300),
                "{method:?}: {spent:?}"
            );
        }
    }

    #[test]
    fn digests_are_taken_as_the_output_is_written() {
        // Larger than a chunk, so the digest is fed several times.
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let big = format!(
            "<r xmlns:p=\"urn:p\">{}</r>",
            "<p:c a=\"&quot;\">x&amp;y</p:c>".repeat(9_000)
        );
        let mut documents = vec![big];
        documents.push(std::fs::read_to_string(format!("{fixtures}/ssp/ssp-both.xml")).unwrap());
        for xml in &documents {
            let document = parse(xml).unwrap();
            for method in [Method::exclusive(), Method::from_uri(INCLUSIVE).unwrap()] {
                let whole = canonicalize(document.root_element(), None, &method);
                assert!(whole.len() > 1000);
                for algorithm in [DigestAlgorithm::Sha256, DigestAlgorithm::Sha512] {
                    let streamed = digest(
                        document.root_element(),
                        None,
                        &method,
                        algorithm,
                        limit_for(&document),
                    )
                    .unwrap();
                    assert_eq!(streamed, algorithm.digest(&whole));
                }
            }
        }
    }

    #[test]
    fn the_output_stops_at_its_limit() {
        // One long URI declared where it isn't used, and many elements that use it: exclusive
        // canonicalization declares it again on each, a thousand times the message's size.
        let uri = format!("urn:{}", "u".repeat(1000));
        let xml = format!(
            "<r><x xmlns:p=\"{uri}\">{}</x></r>",
            "<p:c/>".repeat(19_000)
        );
        let document = parse(&xml).unwrap();
        let apex = document.root_element();
        let limit = limit_for(&document);
        assert_eq!(limit, 4 * xml.len() + 64 * 1024);

        let started = std::time::Instant::now();
        assert_eq!(
            canonicalize_within(apex, None, &Method::exclusive(), limit),
            Err(TooLarge { limit })
        );
        assert_eq!(
            digest(
                apex,
                None,
                &Method::exclusive(),
                DigestAlgorithm::Sha256,
                limit
            ),
            Err(TooLarge { limit })
        );
        assert!(
            started.elapsed() < std::time::Duration::from_millis(300),
            "{:?}",
            started.elapsed()
        );

        // The whole output would be about 19 MB; inclusive canonicalization declares the
        // namespace once, on the element that declares it.
        assert!(canonicalize(apex, None, &Method::exclusive()).len() > 19_000_000);
        let inclusive = Method::from_uri(INCLUSIVE).unwrap();
        assert!(canonicalize_within(apex, None, &inclusive, limit).is_ok());

        // An output exactly at the limit is fine, a byte more isn't.
        let small = parse("<a><b/></a>").unwrap();
        let length = canonicalize(small.root_element(), None, &Method::exclusive()).len();
        assert!(
            canonicalize_within(small.root_element(), None, &Method::exclusive(), length).is_ok()
        );
        assert!(
            canonicalize_within(small.root_element(), None, &Method::exclusive(), length - 1)
                .is_err()
        );
    }

    #[test]
    fn prefix_lists_are_read_sorted_without_repeats() {
        let method = Method::exclusive().with_prefix_list(" xs #default ds xs  saml ");
        assert_eq!(method.inclusive_prefixes, ["", "ds", "saml", "xs"]);
    }

    #[test]
    fn empty_elements_get_end_tags_and_attributes_are_sorted() {
        assert_eq!(
            exclusive(r#"<a z="1" b='2' xmlns:p="urn:p" p:c="3"/>"#),
            r#"<a xmlns:p="urn:p" b="2" z="1" p:c="3"></a>"#
        );
    }

    #[test]
    fn exclusive_renders_only_visibly_utilized_namespaces() {
        let xml = r#"<r xmlns:a="urn:a" xmlns:b="urn:b"><a:c b:d="x"><a:e/></a:c></r>"#;
        let document = parse(xml).unwrap();
        let child = document.root_element().first_element_child().unwrap();
        let output = String::from_utf8(canonicalize(child, None, &Method::exclusive())).unwrap();
        assert_eq!(
            output,
            r#"<a:c xmlns:a="urn:a" xmlns:b="urn:b" b:d="x"><a:e></a:e></a:c>"#
        );

        let output = String::from_utf8(canonicalize(
            child,
            None,
            &Method::from_uri(INCLUSIVE).unwrap(),
        ))
        .unwrap();
        assert_eq!(
            output,
            r#"<a:c xmlns:a="urn:a" xmlns:b="urn:b" b:d="x"><a:e></a:e></a:c>"#
        );
    }

    #[test]
    fn inclusive_namespaces_render_unused_prefixes() {
        let xml = r#"<r xmlns:xs="urn:xs" xmlns:xsi="urn:xsi"><v xsi:type="xs:string">x</v></r>"#;
        let document = parse(xml).unwrap();
        let child = document.root_element().first_element_child().unwrap();
        let plain = String::from_utf8(canonicalize(child, None, &Method::exclusive())).unwrap();
        assert_eq!(
            plain,
            r#"<v xmlns:xsi="urn:xsi" xsi:type="xs:string">x</v>"#
        );

        let listed = Method::exclusive().with_prefix_list("xs");
        let output = String::from_utf8(canonicalize(child, None, &listed)).unwrap();
        assert_eq!(
            output,
            r#"<v xmlns:xs="urn:xs" xmlns:xsi="urn:xsi" xsi:type="xs:string">x</v>"#
        );
    }

    #[test]
    fn default_namespaces_are_declared_and_undeclared() {
        assert_eq!(
            exclusive(r#"<a xmlns="urn:a"><b xmlns=""><c/></b></a>"#),
            r#"<a xmlns="urn:a"><b xmlns=""><c></c></b></a>"#
        );
        assert_eq!(
            inclusive(r#"<a xmlns="urn:a"><b xmlns=""><c/></b></a>"#),
            r#"<a xmlns="urn:a"><b xmlns=""><c></c></b></a>"#
        );
        // A redundant declaration is dropped.
        assert_eq!(
            exclusive(r#"<a xmlns="urn:a"><b xmlns="urn:a"/></a>"#),
            r#"<a xmlns="urn:a"><b></b></a>"#
        );
    }

    #[test]
    fn text_and_attributes_are_escaped() {
        assert_eq!(
            exclusive("<a b=\"&lt;&amp;&quot;&#9;&#10;&#13;'\">&lt;&gt;&amp;&#13;\"'</a>"),
            "<a b=\"&lt;&amp;&quot;&#x9;&#xA;&#xD;'\">&lt;&gt;&amp;&#xD;\"'</a>"
        );
        assert_eq!(exclusive("<a><![CDATA[<x>]]></a>"), "<a>&lt;x&gt;</a>");
        assert_eq!(
            exclusive("<a b=\"x\r\ny\">p\r\nq</a>"),
            "<a b=\"x y\">p\nq</a>"
        );
    }

    #[test]
    fn comments_are_kept_only_with_comments() {
        let xml = "<a><!-- c --><?p d?>x</a>";
        assert_eq!(exclusive(xml), "<a><?p d?>x</a>");
        let document = parse(xml).unwrap();
        let with = Method::from_uri(EXCLUSIVE_WITH_COMMENTS).unwrap();
        assert_eq!(
            String::from_utf8(canonicalize(document.root_element(), None, &with)).unwrap(),
            "<a><!-- c --><?p d?>x</a>"
        );
    }

    #[test]
    fn the_excluded_element_is_left_out() {
        let xml = r#"<a ID="x"><b/><s><t/></s><c/></a>"#;
        let document = parse(xml).unwrap();
        let signature = document
            .descendants()
            .find(|node| node.has_tag_name("s"))
            .unwrap();
        let output = canonicalize(
            document.root_element(),
            Some(signature.id()),
            &Method::exclusive(),
        );
        assert_eq!(
            String::from_utf8(output).unwrap(),
            r#"<a ID="x"><b></b><c></c></a>"#
        );
    }

    #[test]
    fn the_document_keeps_its_top_level_instructions() {
        let document = parse("<?xml version=\"1.0\"?>\n<?a b?><!--c--><r/><?d?>").unwrap();
        let output = canonicalize(document.root(), None, &Method::exclusive());
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "<?a b?>\n<r></r>\n<?d?>"
        );
    }

    #[test]
    fn inclusive_copies_xml_attributes_of_ancestors_onto_the_apex() {
        let xml = r#"<a xml:lang="en" xmlns:p="urn:p"><b><c/></b></a>"#;
        let document = parse(xml).unwrap();
        let b = document.root_element().first_element_child().unwrap();
        let output = canonicalize(b, None, &Method::from_uri(INCLUSIVE).unwrap());
        assert_eq!(
            String::from_utf8(output).unwrap(),
            r#"<b xmlns:p="urn:p" xml:lang="en"><c></c></b>"#
        );
        let output = canonicalize(b, None, &Method::exclusive());
        assert_eq!(String::from_utf8(output).unwrap(), "<b><c></c></b>");
    }
}
