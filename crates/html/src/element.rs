//! The generic element, which every other element is built on.

use std::borrow::Cow;

use laravel::view::Html;

use crate::attributes::Attributes;
use crate::child::Child;

/// The tags that hold nothing and have no end tag.
const VOID: [&str; 16] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "menuitem",
    "meta", "param", "source", "track", "wbr",
];

/// An element with any tag: its attributes and what it holds.
///
/// The elements with a type of their own, such as [`A`](crate::A) and [`Input`](crate::Input),
/// have methods for the attributes they're known for. `Element` is for every other tag:
///
/// ```
/// use laravel_html::Element;
///
/// let section = Element::with_tag("section")
///     .id("intro")
///     .class("hero")
///     .child(Element::with_tag("h1").text("Hello"))
///     .child(Element::with_tag("hr"));
///
/// assert_eq!(
///     section.to_string(),
///     r#"<section class="hero" id="intro"><h1>Hello</h1><hr></section>"#
/// );
/// ```
///
/// An element never changes. Each method takes the element and returns the changed one, so
/// keep what a method returns:
///
/// ```
/// use laravel_html::Element;
///
/// let icon = Element::with_tag("span").class("fa");
///
/// assert_eq!(icon.clone().class("fa-eye").to_string(), r#"<span class="fa fa-eye"></span>"#);
/// assert_eq!(icon.class("fa-bell").to_string(), r#"<span class="fa fa-bell"></span>"#);
/// ```
///
/// Text and attribute values are escaped when the element is rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "an element does nothing until it's rendered or put inside another element"]
pub struct Element {
    pub(crate) tag: String,
    pub(crate) attributes: Attributes,
    pub(crate) children: Vec<Child>,
}

impl Element {
    /// Creates an element with a tag, no attributes and nothing inside.
    ///
    /// A tag is made of letters, digits, `-`, `_`, `:` and `.`, and anything else in the name
    /// is dropped, so that a name can never write other markup. A name with nothing left in
    /// it becomes `div`.
    pub fn with_tag(tag: impl AsRef<str>) -> Self {
        let tag: String = tag
            .as_ref()
            .chars()
            .filter(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ':' | '.')
            })
            .collect();

        Self {
            tag: if tag.is_empty() {
                String::from("div")
            } else {
                tag
            },
            attributes: Attributes::new(),
            children: Vec::new(),
        }
    }

    pub(crate) fn map(self, change: impl FnOnce(Self) -> Self) -> Self {
        change(self)
    }

    pub(crate) const fn inner(&self) -> &Self {
        self
    }

    pub(crate) fn finished(&self) -> Cow<'_, Self> {
        Cow::Borrowed(self)
    }

    pub(crate) fn is_void(&self) -> bool {
        VOID.iter().any(|tag| tag.eq_ignore_ascii_case(&self.tag))
    }

    pub(crate) fn write_open(&self, markup: &mut String) {
        markup.push('<');
        markup.push_str(&self.tag);

        if !self.attributes.is_empty() {
            markup.push(' ');
            self.attributes.write(markup);
        }

        markup.push('>');

        if !self.is_void() {
            for child in &self.children {
                child.write(markup);
            }
        }
    }

    pub(crate) fn write_close(&self, markup: &mut String) {
        if !self.is_void() {
            markup.push_str("</");
            markup.push_str(&self.tag);
            markup.push('>');
        }
    }

    pub(crate) fn write(&self, markup: &mut String) {
        self.write_open(markup);
        self.write_close(markup);
    }
}

base_methods!(Element);
content_methods!(Element);
element_traits!(Element);

/// What every element can do, for code that takes any of them.
///
/// The elements have these methods themselves, so you only need the trait to write a function
/// that accepts any element:
///
/// ```
/// use laravel::view::Html;
/// use laravel_html::{HtmlElement, html};
///
/// fn card(body: impl HtmlElement) -> Html {
///     html().div(body).class("card").render()
/// }
///
/// assert_eq!(
///     card(html().p("Hello")).as_str(),
///     r#"<div class="card"><p>Hello</p></div>"#
/// );
/// ```
pub trait HtmlElement: Clone + Into<Element> + Into<Child> + crate::IntoChildren {
    /// The whole element as markup.
    fn render(&self) -> Html;

    /// The start tag, followed by what the element holds.
    fn open(&self) -> Html;

    /// The end tag, or nothing for an element that has none.
    fn close(&self) -> Html;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw;

    #[test]
    fn an_element_renders_its_tag_attributes_and_children() {
        let element = Element::with_tag("p")
            .attribute("title", "A & B")
            .child("x < y")
            .child(Element::with_tag("br"))
            .child(raw("<b>z</b>"));

        assert_eq!(
            element.to_string(),
            r#"<p title="A &amp; B">x &lt; y<br><b>z</b></p>"#
        );
        assert_eq!(
            element.open().as_str(),
            r#"<p title="A &amp; B">x &lt; y<br><b>z</b>"#
        );
        assert_eq!(element.close().as_str(), "</p>");
        assert_eq!(element.render().as_str(), element.to_string());
    }

    #[test]
    fn a_void_element_has_no_end_tag_and_holds_nothing() {
        for tag in VOID {
            let element = Element::with_tag(tag).child("ignored").text("ignored");

            assert!(element.is_void_element(), "{tag}");
            assert_eq!(element.to_string(), format!("<{tag}>"));
            assert_eq!(element.close().as_str(), "");
        }

        assert!(Element::with_tag("BR").is_void_element());
        assert!(!Element::with_tag("div").is_void_element());
    }

    #[test]
    fn a_tag_keeps_only_what_a_tag_can_be_made_of() {
        assert_eq!(Element::with_tag("my-card").tag(), "my-card");
        assert_eq!(Element::with_tag("svg:rect").tag(), "svg:rect");
        assert_eq!(Element::with_tag("div onclick=x").tag(), "divonclickx");
        assert_eq!(
            Element::with_tag("p><script>").to_string(),
            "<pscript></pscript>"
        );
        assert_eq!(Element::with_tag("").tag(), "div");
        assert_eq!(Element::with_tag("<>").tag(), "div");
    }

    #[test]
    fn attributes_can_be_set_read_and_removed() {
        let element = Element::with_tag("div")
            .attribute("title", "Hi")
            .attributes([("data-a", "1"), ("data-b", "2")])
            .flag("hidden")
            .id("one")
            .id("two");

        assert_eq!(
            element.to_string(),
            r#"<div title="Hi" data-a="1" data-b="2" hidden id="two"></div>"#
        );
        assert_eq!(element.get_attribute("title").as_deref(), Some("Hi"));
        assert_eq!(element.get_attribute("missing"), None);
        assert!(element.has_attribute("hidden"));
        assert!(!element.has_attribute("class"));

        let element = element.forget_attribute("title").forget_attribute("hidden");

        assert_eq!(
            element.to_string(),
            r#"<div data-a="1" data-b="2" id="two"></div>"#
        );
    }

    #[test]
    fn classes_styles_data_and_aria_have_their_own_methods() {
        let element = Element::with_tag("div")
            .class("a")
            .add_class(["b", "a"])
            .class([("c", true), ("d", false)])
            .style([("color", "red"), ("margin", "0")])
            .data("id", 7)
            .aria("label", "Close");

        assert_eq!(
            element.to_string(),
            r#"<div class="a b c" style="color: red; margin: 0" data-id="7" aria-label="Close"></div>"#
        );
        assert_eq!(element.get_attribute("class").as_deref(), Some("a b c"));
        assert_eq!(
            element.forget_attribute("class").get_attribute("class"),
            None
        );
    }

    #[test]
    fn conditions_decide_whether_a_change_is_made() {
        let element = Element::with_tag("div")
            .attribute_if(true, "a", 1)
            .attribute_if(false, "b", 1)
            .attribute_unless(false, "c", 1)
            .attribute_unless(true, "d", 1)
            .attribute_if_some("e", Some(1))
            .attribute_if_some("f", None::<i32>)
            .class_if(true, "g")
            .class_if(false, "h")
            .class_unless(false, "i")
            .class_unless(true, "j")
            .when(true, |element| element.id("k"))
            .when(false, |element| element.id("l"))
            .unless(false, |element| element.data("m", 1))
            .unless(true, |element| element.data("n", 1))
            .when_some(Some("o"), |element, value| element.data("o", value))
            .when_some(None::<&str>, |element, value| element.data("p", value))
            .child_if(true, "q")
            .child_if(false, "r");

        assert_eq!(
            element.to_string(),
            r#"<div class="g i" a="1" c="1" e="1" id="k" data-m="1" data-o="o">q</div>"#
        );
    }

    #[test]
    fn children_can_be_added_prepended_and_replaced() {
        let list = Element::with_tag("ul")
            .children_with(["b", "c"], |item| Element::with_tag("li").text(item))
            .prepend_child(Element::with_tag("li").text("a"))
            .add_child(Element::with_tag("li").text("d"))
            .add_children((Element::with_tag("li").text("e"),))
            .children([Element::with_tag("li").text("f")]);

        assert_eq!(
            list.to_string(),
            "<ul><li>a</li><li>b</li><li>c</li><li>d</li><li>e</li><li>f</li></ul>"
        );

        let list = list
            .set_children(Element::with_tag("li").text("z"))
            .prepend_children(("x", "y"));

        assert_eq!(list.to_string(), "<ul>xy<li>z</li></ul>");
        assert_eq!(list.clone().text("<t>").to_string(), "<ul>&lt;t&gt;</ul>");
        assert_eq!(list.html("<t>").to_string(), "<ul><t></ul>");
    }

    #[test]
    fn an_element_converts_into_markup_and_a_child() {
        let element = Element::with_tag("b").text("x");

        assert_eq!(Html::from(element.clone()).as_str(), "<b>x</b>");
        assert_eq!(Child::from(element.clone()), Child::Element(element));
    }
}
