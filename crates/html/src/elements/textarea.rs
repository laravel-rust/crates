//! The `<textarea>` element.

use std::borrow::Cow;

use crate::Element;

/// A field for longer text, `<textarea>`.
///
/// ```
/// use laravel_html::Textarea;
///
/// let bio = Textarea::new().name("bio").rows(4).value("Hello <world>");
///
/// assert_eq!(
///     bio.to_string(),
///     r#"<textarea name="bio" rows="4">Hello &lt;world&gt;</textarea>"#
/// );
/// ```
///
/// As with an [`Input`](crate::Input), a textarea the [builder](crate::Builder) makes is
/// already filled in from old input or the model. [`initial`](Self::initial) sets the text it
/// starts with, which what the visitor typed replaces, and [`value`](Self::value) sets the
/// text always.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "an element does nothing until it's rendered or put inside another element"]
pub struct Textarea {
    pub(crate) element: Element,
    /// Whether the form that came back decided the text, which the starting value then leaves
    /// alone.
    pub(crate) decided: bool,
}

impl Textarea {
    /// Creates a `<textarea>` with no attributes and no text.
    pub fn new() -> Self {
        Self {
            element: Element::with_tag("textarea"),
            decided: false,
        }
    }

    pub(crate) fn map(mut self, change: impl FnOnce(Element) -> Element) -> Self {
        self.element = change(self.element);
        self
    }

    pub(crate) const fn inner(&self) -> &Element {
        &self.element
    }

    pub(crate) fn finished(&self) -> Cow<'_, Element> {
        Cow::Borrowed(&self.element)
    }

    /// Sets the text of the field, whatever old input or the model say. The text is escaped.
    pub fn value(self, value: impl ToString) -> Self {
        let value = value.to_string();

        // A browser drops a line break right after the start tag, so a text that begins with
        // one gets another, and the visitor's own is kept.
        if value.starts_with('\n') {
            self.text(format!("\n{value}"))
        } else {
            self.text(value)
        }
    }

    /// Sets the text the field starts with.
    ///
    /// It replaces a text the builder took from the model. It doesn't replace what the visitor
    /// typed: when the form came back with the field, what was sent stays.
    pub fn initial(self, value: impl ToString) -> Self {
        if self.decided {
            self
        } else {
            self.value(value)
        }
    }

    /// The number of lines the field shows.
    pub fn rows(self, rows: usize) -> Self {
        self.attribute("rows", rows)
    }

    /// The width of the field, in characters.
    pub fn cols(self, cols: usize) -> Self {
        self.attribute("cols", cols)
    }
}

impl Default for Textarea {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Textarea> for Element {
    fn from(textarea: Textarea) -> Self {
        textarea.element
    }
}

base_methods!(Textarea);
content_methods!(Textarea);
element_traits!(Textarea);
autofocus_methods!(Textarea);
autocomplete_methods!(Textarea);
placeholder_methods!(Textarea);
name_methods!(Textarea);
required_methods!(Textarea);
disabled_methods!(Textarea);
readonly_methods!(Textarea);
length_methods!(Textarea);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_textarea_holds_its_value_as_escaped_text() {
        assert_eq!(Textarea::new().to_string(), "<textarea></textarea>");
        assert_eq!(
            Textarea::new().value("</textarea><script>").to_string(),
            "<textarea>&lt;/textarea&gt;&lt;script&gt;</textarea>"
        );
        assert_eq!(Textarea::default(), Textarea::new());
    }

    #[test]
    fn a_text_that_starts_with_a_line_break_keeps_it() {
        assert_eq!(
            Textarea::new().value("\nsecond line").to_string(),
            "<textarea>\n\nsecond line</textarea>"
        );
        assert_eq!(
            Textarea::new().value("first\nsecond").to_string(),
            "<textarea>first\nsecond</textarea>"
        );
    }

    #[test]
    fn a_textarea_has_the_attributes_of_a_field() {
        let textarea = Textarea::new()
            .name("bio")
            .rows(3)
            .cols(40)
            .placeholder("About you")
            .minlength(10)
            .maxlength(500)
            .autocomplete(false)
            .autofocus()
            .required()
            .readonly()
            .disabled();

        assert_eq!(
            textarea.to_string(),
            r#"<textarea name="bio" rows="3" cols="40" placeholder="About you" minlength="10" maxlength="500" autocomplete="off" autofocus required readonly disabled="disabled"></textarea>"#
        );
    }

    #[test]
    fn a_starting_text_gives_way_to_old_input() {
        assert_eq!(
            Textarea::new().value("model").initial("start").to_string(),
            "<textarea>start</textarea>"
        );

        let mut returned = Textarea::new().value("typed");
        returned.decided = true;

        assert_eq!(
            returned.initial("start").to_string(),
            "<textarea>typed</textarea>"
        );
    }
}
