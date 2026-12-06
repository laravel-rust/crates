//! What an element holds.

use std::borrow::Cow;

use laravel::view::Html;

use crate::element::Element;
use crate::escape::escape_into;

/// One thing inside an element: another element, text, or markup.
///
/// You rarely name this type. Anything that goes inside an element converts into it: text is
/// escaped, an element is written with everything it holds, and markup from
/// [`Html::raw`](laravel::view::Html::raw) or [`raw`] is written as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Child {
    /// An element.
    Element(Element),
    /// Text, which is escaped when it's written.
    Text(String),
    /// Markup, which is written as it is.
    Raw(String),
}

impl Child {
    /// Text, which is escaped when it's written.
    #[must_use]
    pub fn text(text: impl ToString) -> Self {
        Self::Text(text.to_string())
    }

    /// Markup, which is written as it is. Use it only for markup you trust.
    #[must_use]
    pub fn raw(markup: impl Into<String>) -> Self {
        Self::Raw(markup.into())
    }

    pub(crate) fn write(&self, markup: &mut String) {
        match self {
            Self::Element(element) => element.write(markup),
            Self::Text(text) => escape_into(text, markup),
            Self::Raw(raw) => markup.push_str(raw),
        }
    }
}

/// Markup to put inside an element as it is, without escaping.
///
/// Text you give an element is escaped. When you have markup you trust, such as the output of
/// a Markdown renderer, wrap it in `raw`:
///
/// ```
/// use laravel_html::{html, raw};
///
/// assert_eq!(html().p("<b>1</b>").to_string(), "<p>&lt;b&gt;1&lt;/b&gt;</p>");
/// assert_eq!(html().p(raw("<b>1</b>")).to_string(), "<p><b>1</b></p>");
/// ```
///
/// Never wrap what a visitor typed: unescaped markup can run scripts in your page.
#[must_use]
pub fn raw(markup: impl Into<String>) -> Child {
    Child::Raw(markup.into())
}

impl From<Html> for Child {
    fn from(markup: Html) -> Self {
        Self::Raw(markup.into_string())
    }
}

/// What goes inside an element: nothing, one thing, or several things.
///
/// These all work wherever an element or the builder asks for contents:
///
/// ```
/// use laravel_html::{html, raw};
///
/// let html = html();
///
/// // Nothing.
/// assert_eq!(html.div(()).to_string(), "<div></div>");
///
/// // Text and numbers, which are escaped.
/// assert_eq!(html.div("Tom & Jerry").to_string(), "<div>Tom &amp; Jerry</div>");
/// assert_eq!(html.div(42).to_string(), "<div>42</div>");
///
/// // An element.
/// assert_eq!(html.div(html.span("Hi")).to_string(), "<div><span>Hi</span></div>");
///
/// // Several things of different kinds, as a tuple.
/// assert_eq!(
///     html.div((html.span("Hi"), " there ", raw("<hr>"))).to_string(),
///     "<div><span>Hi</span> there <hr></div>"
/// );
///
/// // Several things of one kind, as an array or a `Vec`.
/// assert_eq!(
///     html.div(vec![html.p("One"), html.p("Two")]).to_string(),
///     "<div><p>One</p><p>Two</p></div>"
/// );
///
/// // Something that may not be there.
/// assert_eq!(html.div(None::<&str>).to_string(), "<div></div>");
/// ```
///
/// To make one child from each item of a list, use
/// [`children_with`](crate::Element::children_with).
pub trait IntoChildren {
    /// The children, in order.
    fn into_children(self) -> Vec<Child>;
}

impl IntoChildren for () {
    fn into_children(self) -> Vec<Child> {
        Vec::new()
    }
}

impl IntoChildren for Child {
    fn into_children(self) -> Vec<Child> {
        vec![self]
    }
}

impl IntoChildren for Html {
    fn into_children(self) -> Vec<Child> {
        vec![self.into()]
    }
}

impl From<&str> for Child {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Child {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&String> for Child {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

impl From<Cow<'_, str>> for Child {
    fn from(text: Cow<'_, str>) -> Self {
        Self::Text(text.into_owned())
    }
}

macro_rules! text_children {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoChildren for $ty {
                fn into_children(self) -> Vec<Child> {
                    vec![Child::from(self)]
                }
            }
        )*
    };
}

macro_rules! displayed_children {
    ($($ty:ty),* $(,)?) => {
        $(
            impl From<$ty> for Child {
                fn from(value: $ty) -> Self {
                    Self::Text(value.to_string())
                }
            }

            impl IntoChildren for $ty {
                fn into_children(self) -> Vec<Child> {
                    vec![Child::from(self)]
                }
            }
        )*
    };
}

text_children!(&str, String, &String, Cow<'_, str>);
displayed_children!(
    char, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

impl<T: IntoChildren> IntoChildren for Option<T> {
    fn into_children(self) -> Vec<Child> {
        self.map(IntoChildren::into_children).unwrap_or_default()
    }
}

impl<T: IntoChildren> IntoChildren for Vec<T> {
    fn into_children(self) -> Vec<Child> {
        self.into_iter()
            .flat_map(IntoChildren::into_children)
            .collect()
    }
}

impl<T: IntoChildren, const N: usize> IntoChildren for [T; N] {
    fn into_children(self) -> Vec<Child> {
        self.into_iter()
            .flat_map(IntoChildren::into_children)
            .collect()
    }
}

impl<T: IntoChildren + Clone> IntoChildren for &[T] {
    fn into_children(self) -> Vec<Child> {
        self.iter()
            .cloned()
            .flat_map(IntoChildren::into_children)
            .collect()
    }
}

macro_rules! tuple_children {
    ($($name:ident),+) => {
        impl<$($name: IntoChildren),+> IntoChildren for ($($name,)+) {
            fn into_children(self) -> Vec<Child> {
                #[allow(non_snake_case, reason = "the type parameters name the tuple's fields")]
                let ($($name,)+) = self;
                let mut children = Vec::new();
                $(children.extend($name.into_children());)+

                children
            }
        }
    };
}

tuple_children!(A);
tuple_children!(A, B);
tuple_children!(A, B, C);
tuple_children!(A, B, C, D);
tuple_children!(A, B, C, D, E);
tuple_children!(A, B, C, D, E, F);
tuple_children!(A, B, C, D, E, F, G);
tuple_children!(A, B, C, D, E, F, G, H);
tuple_children!(A, B, C, D, E, F, G, H, I);
tuple_children!(A, B, C, D, E, F, G, H, I, J);
tuple_children!(A, B, C, D, E, F, G, H, I, J, K);
tuple_children!(A, B, C, D, E, F, G, H, I, J, K, L);

#[cfg(test)]
mod tests {
    use super::*;

    fn written(children: impl IntoChildren) -> String {
        let mut markup = String::new();

        for child in children.into_children() {
            child.write(&mut markup);
        }

        markup
    }

    #[test]
    fn text_is_escaped_and_markup_is_not() {
        assert_eq!(written("<i>"), "&lt;i&gt;");
        let owned = String::from("a&b");

        assert_eq!(written(&owned), "a&amp;b");
        assert_eq!(written(owned), "a&amp;b");
        assert_eq!(written(Cow::Borrowed("\"")), "&quot;");
        assert_eq!(written(raw("<i>")), "<i>");
        assert_eq!(written(Html::raw("<i>")), "<i>");
        assert_eq!(written(Child::text(1.5)), "1.5");
        assert_eq!(written(Child::raw("<br>")), "<br>");
    }

    #[test]
    fn numbers_and_characters_are_written_as_text() {
        assert_eq!(written(7_u8), "7");
        assert_eq!(written(-3_i64), "-3");
        assert_eq!(written(2.5_f64), "2.5");
        assert_eq!(written('<'), "&lt;");
    }

    #[test]
    fn lists_options_and_tuples_are_flattened_in_order() {
        assert_eq!(written(()), "");
        assert_eq!(written(None::<&str>), "");
        assert_eq!(written(Some("a")), "a");
        assert_eq!(written(vec!["a", "b"]), "ab");
        assert_eq!(written(["a", "b"]), "ab");
        assert_eq!(written(["a", "b"].as_slice()), "ab");
        assert_eq!(written(("a", 1, raw("<br>"), Some('z'))), "a1<br>z");
        assert_eq!(written((vec!["a", "b"], ("c", ("d",)))), "abcd");
        assert_eq!(
            written((
                "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12"
            )),
            "123456789101112"
        );
    }
}
