//! XML parsing for SAML messages: strict, bounded, and without DTDs.

pub(crate) mod c14n;
pub(crate) mod dsig;
pub(crate) mod enc;

use roxmltree::{Document, Node, NodeType, ParsingOptions};

use crate::error::Invalid;

pub(crate) const NS_SAML: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
pub(crate) const NS_SAMLP: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
pub(crate) const NS_MD: &str = "urn:oasis:names:tc:SAML:2.0:metadata";
pub(crate) const NS_DS: &str = "http://www.w3.org/2000/09/xmldsig#";
pub(crate) const NS_XENC: &str = "http://www.w3.org/2001/04/xmlenc#";
pub(crate) const NS_XENC11: &str = "http://www.w3.org/2009/xmlenc11#";
pub(crate) const NS_EXC_C14N: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
pub(crate) const NS_XML: &str = "http://www.w3.org/XML/1998/namespace";

/// How large a document may be. The shape limits below ([`MAX_ATTRIBUTES`] and the others)
/// apply to every document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The most bytes.
    pub(crate) bytes: usize,
    /// The most nodes: elements, text, comments and processing instructions.
    pub(crate) nodes: u32,
    /// The most namespace declarations in the whole document.
    pub(crate) declarations: usize,
}

impl Limits {
    /// Messages from identity providers, unless the application sets other sizes:
    /// `SAML2_MAX_MESSAGE_SIZE` and `SAML2_MAX_MESSAGE_NODES`.
    pub(crate) const MESSAGES: Self = Self::messages(512 * 1024, 20_000);

    /// The limits of messages from identity providers of at most `bytes` and `nodes`: one
    /// namespace declaration for each [`BYTES_PER_DECLARATION`] bytes.
    pub(crate) const fn messages(bytes: usize, nodes: u32) -> Self {
        Self {
            bytes,
            nodes,
            declarations: bytes / BYTES_PER_DECLARATION,
        }
    }

    /// The application's own files and XML: identity provider metadata files, and what it
    /// signs itself.
    pub(crate) const LOCAL: Self = Self {
        bytes: 16 * 1024 * 1024,
        nodes: 2_000_000,
        declarations: usize::MAX,
    };
}

/// How many bytes of a message's size limit allow one namespace declaration. Okta and
/// OpenSAML (Shibboleth) declare two on every attribute value, which takes about 200 bytes with
/// the value, so this leaves them room to spare: 8,192 declarations in 512 KiB.
pub(crate) const BYTES_PER_DECLARATION: usize = 64;
/// The most attributes on one element, namespace declarations included. roxmltree compares
/// each attribute of an element with every earlier one, so this bounds that work.
pub(crate) const MAX_ATTRIBUTES: usize = 64;
/// The longest namespace URI, in bytes as written. Canonicalization may write a URI again on
/// many elements, so a long one would multiply; SAML's are under a hundred bytes.
pub(crate) const MAX_NAMESPACE_URI: usize = 1024;
/// The most namespace declarations in scope at one element: its own and its ancestors'.
/// roxmltree copies them for each element that declares one more, and canonicalization looks
/// them up.
pub(crate) const MAX_NAMESPACES_IN_SCOPE: usize = 64;
/// The deepest nesting of elements a document may have. SAML messages are a dozen deep.
pub(crate) const MAX_DEPTH: usize = 64;

/// Parse a message from an identity provider, with the default [`Limits::MESSAGES`].
pub(crate) fn parse(text: &str) -> Result<Document<'_>, Invalid> {
    parse_with(text, Limits::MESSAGES)
}

/// Parse a document. Documents with a DTD (`<!DOCTYPE`) or entity declarations are refused
/// before parsing, so neither external entities nor entity expansion can happen. A linear scan
/// then refuses documents over the limits before roxmltree reads them, so no shape of document
/// costs more than a pass over its bytes before it is refused. (What canonicalization may cost
/// afterwards has its own limit: see the c14n module.)
pub(crate) fn parse_with(text: &str, limits: Limits) -> Result<Document<'_>, Invalid> {
    if text.len() > limits.bytes {
        return Err(Invalid::new(
            "xml",
            format!("the XML message is larger than {} KiB", limits.bytes / 1024),
        ));
    }
    if text.contains("<!DOCTYPE") || text.contains("<!ENTITY") {
        return Err(Invalid::new(
            "xml",
            "the XML message has a DTD or entity declarations, which are refused",
        ));
    }
    prescan(text, limits)?;

    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: limits.nodes,
        entity_resolver: None,
    };
    Document::parse_with_options(text, options)
        .map_err(|error| Invalid::new("xml", format!("the XML message isn't well formed: {error}")))
}

/// One pass over the document's bytes that counts, per start tag, its attributes and namespace
/// declarations, and keeps a stack of what each open element declared. It refuses documents
/// over the shape limits, and some that aren't well formed; roxmltree checks the rest.
fn prescan(text: &str, limits: Limits) -> Result<(), Invalid> {
    let malformed = || Invalid::new("xml", "the XML message isn't well formed");
    let bytes = text.as_bytes();
    let find = |from: usize, byte: u8| {
        bytes[from..]
            .iter()
            .position(|b| *b == byte)
            .map(|at| from + at)
    };
    let find_end = |from: usize, end: &[u8]| {
        bytes[from..]
            .windows(end.len())
            .position(|window| window == end)
            .map(|at| from + at + end.len())
    };

    // The namespace declarations of each open element, and how many are in scope.
    let mut open: Vec<usize> = Vec::new();
    let mut in_scope = 0;
    let mut declarations = 0;
    let mut index = 0;
    while let Some(start) = find(index, b'<') {
        let rest = &bytes[start..];
        if rest.starts_with(b"<!--") {
            index = find_end(start + 4, b"-->").ok_or_else(malformed)?;
        } else if rest.starts_with(b"<![CDATA[") {
            index = find_end(start + 9, b"]]>").ok_or_else(malformed)?;
        } else if rest.starts_with(b"<?") {
            index = find_end(start + 2, b"?>").ok_or_else(malformed)?;
        } else if rest.starts_with(b"<!") {
            return Err(Invalid::new(
                "xml",
                "the XML message has a DTD or entity declarations, which are refused",
            ));
        } else if rest.starts_with(b"</") {
            index = find(start + 2, b'>').ok_or_else(malformed)? + 1;
            in_scope -= open.pop().ok_or_else(malformed)?;
        } else {
            let tag = start_tag(bytes, start + 1).ok_or_else(malformed)?;
            if tag.attributes > MAX_ATTRIBUTES {
                return Err(Invalid::new(
                    "xml",
                    format!(
                        "an element of the XML message has more than {MAX_ATTRIBUTES} attributes"
                    ),
                ));
            }
            declarations += tag.declarations;
            if declarations > limits.declarations {
                return Err(Invalid::new(
                    "xml",
                    format!(
                        "the XML message has more than {} namespace declarations",
                        limits.declarations
                    ),
                ));
            }
            if in_scope + tag.declarations > MAX_NAMESPACES_IN_SCOPE {
                return Err(Invalid::new(
                    "xml",
                    format!(
                        "an element of the XML message has more than {MAX_NAMESPACES_IN_SCOPE} namespace declarations in scope"
                    ),
                ));
            }
            if tag.longest_uri > MAX_NAMESPACE_URI {
                return Err(Invalid::new(
                    "xml",
                    format!(
                        "a namespace URI of the XML message is longer than {MAX_NAMESPACE_URI} bytes"
                    ),
                ));
            }
            if open.len() + 1 > MAX_DEPTH {
                return Err(Invalid::new(
                    "xml",
                    format!("the XML message is nested deeper than {MAX_DEPTH} elements"),
                ));
            }
            if !tag.self_closing {
                open.push(tag.declarations);
                in_scope += tag.declarations;
            }
            index = tag.end;
        }
    }
    Ok(())
}

/// What [`prescan`] reads from a start tag.
struct StartTag {
    attributes: usize,
    declarations: usize,
    /// The length of its longest namespace declaration's value, as written.
    longest_uri: usize,
    self_closing: bool,
    /// Just after its `>`.
    end: usize,
}

/// Read the start tag whose name begins at `index`: `name (S attr S? = S? quoted)* S? /? >`.
fn start_tag(bytes: &[u8], mut index: usize) -> Option<StartTag> {
    let is_space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
    let at = |index: usize| bytes.get(index).copied();

    while at(index).is_some_and(|byte| !is_space(byte) && byte != b'>' && byte != b'/') {
        index += 1;
    }
    let mut tag = StartTag {
        attributes: 0,
        declarations: 0,
        longest_uri: 0,
        self_closing: false,
        end: 0,
    };
    loop {
        while at(index).is_some_and(is_space) {
            index += 1;
        }
        match at(index)? {
            b'>' => {
                tag.end = index + 1;
                return Some(tag);
            }
            b'/' => {
                if at(index + 1)? != b'>' {
                    return None;
                }
                tag.self_closing = true;
                tag.end = index + 2;
                return Some(tag);
            }
            _ => {}
        }
        let name_start = index;
        while at(index)
            .is_some_and(|byte| !is_space(byte) && byte != b'=' && byte != b'>' && byte != b'/')
        {
            index += 1;
        }
        let name = &bytes[name_start..index];
        while at(index).is_some_and(is_space) {
            index += 1;
        }
        if name.is_empty() || at(index)? != b'=' {
            return None;
        }
        index += 1;
        while at(index).is_some_and(is_space) {
            index += 1;
        }
        let quote = at(index)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let value_length = bytes[index + 1..].iter().position(|byte| *byte == quote)?;
        index += 1 + value_length + 1;
        tag.attributes += 1;
        if name == b"xmlns" || name.starts_with(b"xmlns:") {
            tag.declarations += 1;
            tag.longest_uri = tag.longest_uri.max(value_length);
        }
    }
}

/// Whether the node is the element `{namespace}name`.
pub(crate) fn is(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node.tag_name().namespace() == Some(namespace)
}

/// The element children of a node.
pub(crate) fn elements<'a, 'input>(
    node: Node<'a, 'input>,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

/// The element children `{namespace}name` of a node.
pub(crate) fn children<'a, 'input>(
    node: Node<'a, 'input>,
    namespace: &'static str,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |child| is(*child, namespace, name))
}

/// The only element child `{namespace}name`, if there is exactly one.
pub(crate) fn only_child<'a, 'input>(
    node: Node<'a, 'input>,
    namespace: &'static str,
    name: &'static str,
) -> Result<Option<Node<'a, 'input>>, Invalid> {
    let mut found = children(node, namespace, name);
    let first = found.next();
    if found.next().is_some() {
        return Err(Invalid::new(
            "xml",
            format!("<{}> has more than one <{name}>", node.tag_name().name()),
        ));
    }
    Ok(first)
}

/// The text of an element that may only hold text: its text and CDATA joined, with comments
/// and processing instructions skipped. An element child is refused.
///
/// Joining every text node keeps a comment from cutting a value short: the signature doesn't
/// cover comments, so `admin@example.com<!---->.evil.example` is read as the whole
/// `admin@example.com.evil.example` that the identity provider signed.
pub(crate) fn text(node: Node<'_, '_>) -> Result<String, Invalid> {
    let mut value = String::new();
    for child in node.children() {
        match child.node_type() {
            NodeType::Text => value.push_str(child.text().unwrap_or_default()),
            NodeType::Element => {
                return Err(Invalid::new(
                    "xml",
                    format!(
                        "<{}> holds an element where only text is allowed",
                        node.tag_name().name()
                    ),
                ));
            }
            _ => {}
        }
    }
    Ok(value)
}

/// The string value of an element: every text node below it, joined in document order.
pub(crate) fn string_value(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|text| text.text())
        .collect()
}

/// Whether a string is XML whitespace only.
pub(crate) fn is_blank(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
}

/// Refuse text other than whitespace directly inside an element that only holds elements.
pub(crate) fn only_elements(node: Node<'_, '_>) -> Result<(), Invalid> {
    for child in node.children() {
        if child.is_text() && !is_blank(child.text().unwrap_or_default()) {
            return Err(Invalid::new(
                "xml",
                format!(
                    "<{}> holds text where only elements are allowed",
                    node.tag_name().name()
                ),
            ));
        }
    }
    Ok(())
}

/// The qualified name of an element as written in the document (`saml:Assertion`).
pub(crate) fn qname<'input>(node: Node<'_, 'input>) -> &'input str {
    let source = node.document().input_text();
    let start = node.range().start + 1;
    let rest = &source[start..];
    let end = rest
        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    &rest[..end]
}

/// The prefix of an element as written in the document, `""` for none.
pub(crate) fn prefix<'input>(node: Node<'_, 'input>) -> &'input str {
    qname(node).split_once(':').map_or("", |(prefix, _)| prefix)
}

/// The byte offset just after the `>` that ends an element's start tag.
pub(crate) fn start_tag_end(node: Node<'_, '_>) -> usize {
    let source = node.document().input_text().as_bytes();
    let mut quote = None;
    let mut index = node.range().start;
    while index < source.len() {
        let byte = source[index];
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return index + 1,
            None => {}
        }
        index += 1;
    }
    source.len()
}

/// Escape text for an element's content.
pub(crate) fn escape_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Escape text for an attribute value in double quotes.
pub(crate) fn escape_attribute(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\n' => escaped.push_str("&#10;"),
            '\r' => escaped.push_str("&#13;"),
            '\t' => escaped.push_str("&#9;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Every element of the document that has an `ID`, `Id`, `id` or `xml:id` attribute with this
/// value.
pub(crate) fn count_ids(document: &Document<'_>, id: &str) -> usize {
    document
        .descendants()
        .filter(Node::is_element)
        .filter(|node| {
            node.attributes().any(|attribute| {
                let name = attribute.name();
                let named = match attribute.namespace() {
                    None => name == "ID" || name == "Id" || name == "id",
                    Some(namespace) => namespace == NS_XML && name == "id",
                };
                named && attribute.value() == id
            })
        })
        .count()
}

/// Refuse a document in which two elements share an `ID` value.
pub(crate) fn ensure_unique_ids(document: &Document<'_>) -> Result<(), Invalid> {
    let mut seen = std::collections::HashSet::new();
    for node in document.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("ID")
            && !seen.insert(id)
        {
            return Err(Invalid::new(
                "duplicate_id",
                format!("two elements of the message have the ID `{id}`"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dtds_and_entities_are_refused() {
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/passwd">]><r>&x;</r>"#;
        assert_eq!(parse(xxe).unwrap_err().code, "xml");

        let empty = "<!DOCTYPE r><r/>";
        assert!(parse(empty).is_err());

        let laughs = r#"<!DOCTYPE r [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;&a;&a;">]><r>&b;</r>"#;
        assert!(parse(laughs).is_err());

        let unknown = "<r>&nbsp;</r>";
        assert!(parse(unknown).is_err());
    }

    #[test]
    fn the_first_pass_counts_attributes_and_namespaces() {
        let attributes = |count: usize| -> String {
            let attributes: String = (0..count).map(|index| format!(" a{index}='>'")).collect();
            format!("<r{attributes}/>")
        };
        assert!(parse(&attributes(MAX_ATTRIBUTES)).is_ok());
        assert!(parse(&attributes(MAX_ATTRIBUTES + 1)).is_err());

        // Declarations in scope add up down the tree, and are let go at end tags.
        let nested = |each: usize, depth: usize| -> String {
            let open: String = (0..depth)
                .map(|level| {
                    let declared: String = (0..each)
                        .map(|index| format!(" xmlns:p{level}x{index}=\"u\""))
                        .collect();
                    format!("<e{declared}>")
                })
                .collect();
            let close: String = (0..depth).map(|_| "</e>").collect();
            format!("<r>{open}{close}</r>")
        };
        assert!(parse(&nested(8, 8)).is_ok());
        assert!(parse(&nested(8, 9)).is_err());
        let siblings: String = (0..200)
            .map(|index| format!("<c xmlns:p=\"u{index}\"/>"))
            .collect();
        assert!(
            parse(&format!("<r>{siblings}</r>")).is_ok(),
            "siblings don't add up"
        );

        // Namespace URIs are at most 1 KiB, as written; other values may be longer.
        let uri = |length: usize| format!("<r xmlns:p=\"{}\"/>", "u".repeat(length));
        assert!(parse(&uri(MAX_NAMESPACE_URI)).is_ok());
        assert!(parse(&uri(MAX_NAMESPACE_URI + 1)).is_err());
        assert!(parse(&format!("<r xmlns=\"{}\"/>", "u".repeat(2000))).is_err());
        assert!(parse(&format!("<r a=\"{}\"/>", "u".repeat(100_000))).is_ok());

        // What looks like markup inside comments, CDATA, instructions and values is skipped.
        let hidden = r#"<r a="x>y" b='>'><!-- <x y="1" z="2"> --><![CDATA[<x>]]><?pi <x>?></r>"#;
        assert!(parse(hidden).is_ok());

        // Some malformed documents are refused by the first pass, the rest by roxmltree.
        for broken in [
            "<r",
            "<r a=\"1></r>",
            "<r a></r>",
            "<r>x</r></s>",
            "<r><!-- x</r>",
        ] {
            assert!(parse(broken).is_err(), "{broken}");
        }
    }

    #[test]
    fn declarations_per_message_follow_the_size_limit() {
        // Two declarations on each of many elements, as Okta writes attribute values.
        let values = |count: usize| -> String {
            let values: String = (0..count)
                .map(|index| {
                    format!(
                        "<v xmlns:xs=\"urn:xs\" xmlns:xsi=\"urn:xsi\" xsi:type=\"xs:string\">{index}</v>"
                    )
                })
                .collect();
            format!("<r>{values}</r>")
        };
        assert_eq!(Limits::MESSAGES.declarations, 8192);
        assert!(parse(&values(4096)).is_ok());
        assert!(parse(&values(4097)).is_err());
        let larger = Limits::messages(1024 * 1024, 40_000);
        assert_eq!(larger.declarations, 16_384);
        assert!(parse_with(&values(5000), larger).is_ok());
    }

    #[test]
    fn messages_and_local_files_have_their_own_limits() {
        let big = format!("<r>{}</r>", "x".repeat(600 * 1024));
        assert!(parse(&big).is_err());
        assert!(parse_with(&big, Limits::LOCAL).is_ok());
        let many = format!("<r>{}</r>", "<c/>".repeat(25_000));
        assert!(parse(&many).is_err());
        assert!(parse_with(&many, Limits::LOCAL).is_ok());
    }

    #[test]
    fn deep_nesting_is_refused() {
        let deep = format!("{}{}", "<a>".repeat(70), "</a>".repeat(70));
        assert!(parse(&deep).is_err());
        let fine = format!("{}{}", "<a>".repeat(30), "</a>".repeat(30));
        assert!(parse(&fine).is_ok());
    }

    #[test]
    fn text_joins_text_around_comments() {
        let document =
            parse("<n>admin@example.com<!---->.evil.example<?pi x?><![CDATA[!]]></n>").unwrap();
        assert_eq!(
            text(document.root_element()).unwrap(),
            "admin@example.com.evil.example!"
        );

        let nested = parse("<n>a<b>c</b></n>").unwrap();
        assert!(text(nested.root_element()).is_err());
        assert_eq!(string_value(nested.root_element()), "ac");
    }

    #[test]
    fn qualified_names_come_from_the_source() {
        let document =
            parse(r#"<saml:Assertion xmlns:saml="urn:x" ID="a"><saml:Issuer/></saml:Assertion>"#)
                .unwrap();
        let root = document.root_element();
        assert_eq!(qname(root), "saml:Assertion");
        assert_eq!(prefix(root), "saml");
        assert_eq!(
            &document.input_text()[start_tag_end(root)..start_tag_end(root) + 6],
            "<saml:"
        );
    }

    #[test]
    fn duplicate_ids_are_found() {
        let document = parse(r#"<r ID="a"><c ID="a"/></r>"#).unwrap();
        assert!(ensure_unique_ids(&document).is_err());
        assert_eq!(count_ids(&document, "a"), 2);
    }
}
