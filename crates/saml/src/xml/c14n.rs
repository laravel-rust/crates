//! Canonical XML 1.0 and Exclusive XML Canonicalization 1.0, over a subtree of a parsed
//! document, for signature references and `SignedInfo`.
//!
//! The node-set is always a whole element (or the whole document) minus, optionally, one
//! element and everything under it: the `Signature` that the enveloped-signature transform
//! removes. The walk keeps its own stack, so deep documents can't overflow the call stack.

use std::collections::BTreeMap;
use std::rc::Rc;

use roxmltree::{Node, NodeId, NodeType};

use super::{NS_XML, prefix};

/// The algorithm URIs this module implements.
pub(crate) const EXCLUSIVE: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
pub(crate) const EXCLUSIVE_WITH_COMMENTS: &str =
    "http://www.w3.org/2001/10/xml-exc-c14n#WithComments";
pub(crate) const INCLUSIVE: &str = "http://www.w3.org/TR/2001/REC-xml-c14n-20010315";
pub(crate) const INCLUSIVE_WITH_COMMENTS: &str =
    "http://www.w3.org/TR/2001/REC-xml-c14n-20010315#WithComments";

/// How to canonicalize.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Method {
    pub(crate) exclusive: bool,
    pub(crate) comments: bool,
    /// For the exclusive method: the `InclusiveNamespaces PrefixList`, with `#default` read as
    /// the empty prefix.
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
        self
    }
}

/// The namespace declarations rendered by the output ancestors: prefix (`""` for the default
/// namespace) to URI.
type Rendered = Rc<BTreeMap<String, String>>;

enum Step<'a, 'input> {
    Open(Node<'a, 'input>, Rendered),
    Close(&'input str),
}

/// Canonicalize `apex` (an element, or the document's root node) without `exclude` and its
/// descendants.
pub(crate) fn canonicalize(
    apex: Node<'_, '_>,
    exclude: Option<NodeId>,
    method: &Method,
) -> Vec<u8> {
    let mut output = String::new();

    if apex.node_type() == NodeType::Root {
        let mut seen_element = false;
        for child in apex.children() {
            match child.node_type() {
                NodeType::Element => {
                    walk(child, exclude, method, &mut output);
                    seen_element = true;
                }
                NodeType::PI if child.pi().is_some() => {
                    if seen_element {
                        output.push('\n');
                    }
                    push_pi(child, &mut output);
                    if !seen_element {
                        output.push('\n');
                    }
                }
                NodeType::Comment if method.comments => {
                    if seen_element {
                        output.push('\n');
                    }
                    push_comment(child, &mut output);
                    if !seen_element {
                        output.push('\n');
                    }
                }
                _ => {}
            }
        }
    } else {
        walk(apex, exclude, method, &mut output);
    }

    output.into_bytes()
}

fn walk(apex: Node<'_, '_>, exclude: Option<NodeId>, method: &Method, output: &mut String) {
    let mut stack = vec![Step::Open(apex, Rc::new(BTreeMap::new()))];

    while let Some(step) = stack.pop() {
        match step {
            Step::Close(qname) => {
                output.push_str("</");
                output.push_str(qname);
                output.push('>');
            }
            Step::Open(node, rendered) => match node.node_type() {
                NodeType::Element => {
                    if Some(node.id()) == exclude {
                        continue;
                    }
                    let rendered = open_element(node, node == apex, &rendered, method, output);
                    stack.push(Step::Close(super::qname(node)));
                    for child in node.children().collect::<Vec<_>>().into_iter().rev() {
                        stack.push(Step::Open(child, Rc::clone(&rendered)));
                    }
                }
                NodeType::Text => push_text(node.text().unwrap_or_default(), output),
                NodeType::Comment if method.comments => push_comment(node, output),
                NodeType::PI => push_pi(node, output),
                _ => {}
            },
        }
    }
}

/// Write an element's start tag and return the namespace context its children inherit.
fn open_element(
    node: Node<'_, '_>,
    is_apex: bool,
    rendered: &Rendered,
    method: &Method,
    output: &mut String,
) -> Rendered {
    // The namespaces in scope here, with the default namespace as "".
    let mut in_scope: BTreeMap<&str, &str> = BTreeMap::new();
    for namespace in node.namespaces() {
        let name = namespace.name().unwrap_or("");
        if name == "xml" {
            continue;
        }
        in_scope.insert(name, namespace.uri());
    }

    // The prefixes whose declarations may be rendered here.
    let mut candidates: Vec<String> = if method.exclusive {
        let mut used = vec![prefix(node).to_owned()];
        for attribute in node.attributes() {
            let attribute_prefix = attribute_prefix(node, &attribute);
            if !attribute_prefix.is_empty() {
                used.push(attribute_prefix.to_owned());
            }
        }
        for listed in &method.inclusive_prefixes {
            if in_scope.contains_key(listed.as_str()) || listed.is_empty() {
                used.push(listed.clone());
            }
        }
        used
    } else {
        let mut all: Vec<String> = in_scope.keys().map(|name| (*name).to_owned()).collect();
        // The default namespace may need undeclaring even when nothing binds it here.
        all.push(String::new());
        all
    };
    candidates.sort();
    candidates.dedup();

    let mut context = (**rendered).clone();
    let mut declarations = String::new();
    for candidate in &candidates {
        if candidate == "xml" {
            continue;
        }
        let uri = in_scope.get(candidate.as_str()).copied();
        if candidate.is_empty() {
            let uri = uri.unwrap_or("");
            let current = context.get("").map_or("", String::as_str);
            if uri != current {
                declarations.push_str(" xmlns=\"");
                push_attribute_value(uri, &mut declarations);
                declarations.push('"');
                context.insert(String::new(), uri.to_owned());
            }
        } else if let Some(uri) = uri
            && context.get(candidate.as_str()).map(String::as_str) != Some(uri)
        {
            declarations.push_str(" xmlns:");
            declarations.push_str(candidate);
            declarations.push_str("=\"");
            push_attribute_value(uri, &mut declarations);
            declarations.push('"');
            context.insert(candidate.clone(), uri.to_owned());
        }
    }

    // Attributes, sorted by namespace URI and then local name.
    let mut attributes: Vec<(String, String, String, String)> = node
        .attributes()
        .map(|attribute| {
            (
                attribute.namespace().unwrap_or("").to_owned(),
                attribute.name().to_owned(),
                attribute_qname(node, &attribute).to_owned(),
                attribute.value().to_owned(),
            )
        })
        .collect();

    // Canonical XML 1.0 copies the xml:* attributes of omitted ancestors onto the apex.
    if !method.exclusive && is_apex {
        for ancestor in node.ancestors().skip(1).filter(Node::is_element) {
            for attribute in ancestor.attributes() {
                if attribute.namespace() == Some(NS_XML)
                    && !attributes.iter().any(|(namespace, name, ..)| {
                        namespace == NS_XML && name == attribute.name()
                    })
                {
                    attributes.push((
                        NS_XML.to_owned(),
                        attribute.name().to_owned(),
                        format!("xml:{}", attribute.name()),
                        attribute.value().to_owned(),
                    ));
                }
            }
        }
    }
    attributes.sort_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));

    output.push('<');
    output.push_str(super::qname(node));
    output.push_str(&declarations);
    for (_, _, qname, value) in &attributes {
        output.push(' ');
        output.push_str(qname);
        output.push_str("=\"");
        push_attribute_value(value, output);
        output.push('"');
    }
    output.push('>');

    if context == **rendered {
        Rc::clone(rendered)
    } else {
        Rc::new(context)
    }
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

fn push_text(text: &str, output: &mut String) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\r' => output.push_str("&#xD;"),
            other => output.push(other),
        }
    }
}

fn push_attribute_value(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '"' => output.push_str("&quot;"),
            '\t' => output.push_str("&#x9;"),
            '\n' => output.push_str("&#xA;"),
            '\r' => output.push_str("&#xD;"),
            other => output.push(other),
        }
    }
}

fn push_comment(node: Node<'_, '_>, output: &mut String) {
    output.push_str("<!--");
    output.push_str(node.text().unwrap_or_default());
    output.push_str("-->");
}

fn push_pi(node: Node<'_, '_>, output: &mut String) {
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
