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

/// The largest XML message accepted, once decoded.
pub(crate) const MAX_XML_BYTES: usize = 1024 * 1024;
/// The most nodes a message may have.
const MAX_NODES: u32 = 100_000;
/// The deepest nesting of elements a message may have. SAML messages are a dozen deep.
const MAX_DEPTH: usize = 64;

/// Parse a message. Documents with a DTD (`<!DOCTYPE`) or entity declarations are refused
/// before parsing, so neither external entities nor entity expansion can happen. Messages
/// over 1 MiB, with more than 100,000 nodes or nested deeper than 64 elements are refused too.
pub(crate) fn parse(text: &str) -> Result<Document<'_>, Invalid> {
    if text.len() > MAX_XML_BYTES {
        return Err(Invalid::new("xml", "the XML message is larger than 1 MiB"));
    }
    if text.contains("<!DOCTYPE") || text.contains("<!ENTITY") {
        return Err(Invalid::new(
            "xml",
            "the XML message has a DTD or entity declarations, which are refused",
        ));
    }

    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        entity_resolver: None,
    };
    let document = Document::parse_with_options(text, options).map_err(|error| {
        Invalid::new("xml", format!("the XML message isn't well formed: {error}"))
    })?;

    // Walk the tree without recursion to measure its depth.
    let mut stack = vec![(document.root(), 0usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(Invalid::new("xml", "the XML message is nested too deeply"));
        }
        for child in node.children().filter(Node::is_element) {
            stack.push((child, depth + 1));
        }
    }

    Ok(document)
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
