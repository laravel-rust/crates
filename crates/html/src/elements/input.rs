//! The `<input>` element.

use std::borrow::Cow;

use crate::Element;
use crate::datetime::Format;

/// A field, `<input>`.
///
/// ```
/// use laravel_html::Input;
///
/// let email = Input::new()
///     .type_("email")
///     .name("email")
///     .placeholder("you@example.com")
///     .required();
///
/// assert_eq!(
///     email.to_string(),
///     r#"<input type="email" name="email" placeholder="you@example.com" required>"#
/// );
/// ```
///
/// An input made with `Input::new()` has only what you give it. The inputs the
/// [builder](crate::Builder) makes are already filled in from old input or the model, and for
/// those there are two ways to give a value:
///
/// - [`initial`](Self::initial) is the value the field starts with. What the visitor typed in
///   a form that came back with errors replaces it.
/// - [`value`](Self::value) is the value, always.
///
/// ```
/// use laravel_html::html;
/// use serde_json::json;
///
/// // The form came back with errors, and the visitor had typed "Taylor".
/// let html = html().old_input(json!({ "name": "Taylor" }));
///
/// assert_eq!(
///     html.text("name").initial("Guest").to_string(),
///     r#"<input type="text" name="name" id="name" value="Taylor">"#
/// );
/// assert_eq!(
///     html.text("name").value("Guest").to_string(),
///     r#"<input type="text" name="name" id="name" value="Guest">"#
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "an element does nothing until it's rendered or put inside another element"]
pub struct Input {
    pub(crate) element: Element,
    /// Whether the form that came back decided the value or the checked state, which the
    /// starting value then leaves alone.
    pub(crate) decided: bool,
    /// The format the builder writes this input's dates and times in.
    pub(crate) format: Option<Format>,
}

impl Input {
    /// Creates an `<input>` with no attributes.
    pub fn new() -> Self {
        Self {
            element: Element::with_tag("input"),
            decided: false,
            format: None,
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

    /// Sets the value the field starts with.
    ///
    /// It replaces a value the builder took from the model. It doesn't replace what the
    /// visitor typed: when the form came back with the field, what was sent stays, even when
    /// the visitor emptied the field.
    ///
    /// On the inputs that [`date`](crate::Builder::date), [`datetime`](crate::Builder::datetime)
    /// and [`time`](crate::Builder::time) make, the value is written in the format the input
    /// needs.
    pub fn initial(self, value: impl ToString) -> Self {
        if self.decided {
            return self;
        }

        let value = value.to_string();
        let value = match self.format {
            Some(format) => format.apply(&value),
            None => value,
        };

        self.value(value)
    }

    /// Checks the checkbox or radio button.
    pub fn checked(self) -> Self {
        self.attribute("checked", "checked")
    }

    /// Checks the checkbox or radio button when the condition holds, and unchecks it when it
    /// doesn't.
    pub fn checked_if(self, condition: bool) -> Self {
        if condition {
            self.checked()
        } else {
            self.unchecked()
        }
    }

    /// Unchecks the checkbox or radio button.
    pub fn unchecked(self) -> Self {
        self.forget_attribute("checked")
    }

    /// Sets whether a checkbox or a radio button starts checked.
    ///
    /// On a checkbox it replaces what the builder took from the model. On a radio button it
    /// says which button of a group is checked while the model has no choice.
    ///
    /// Either way it doesn't replace what the visitor chose: once the form has come back, a
    /// box is checked only when it was sent.
    pub fn initially_checked(self, checked: bool) -> Self {
        if self.decided {
            self
        } else {
            self.checked_if(checked)
        }
    }

    /// The width of the field, in characters.
    pub fn size(self, size: usize) -> Self {
        self.attribute("size", size)
    }

    /// The smallest value a number, range or date field accepts.
    pub fn min(self, min: impl ToString) -> Self {
        self.attribute("min", min)
    }

    /// The largest value a number, range or date field accepts.
    pub fn max(self, max: impl ToString) -> Self {
        self.attribute("max", max)
    }

    /// The steps a number, range or date field moves in.
    pub fn step(self, step: impl ToString) -> Self {
        self.attribute("step", step)
    }

    /// Writes the value the input has in the format its type needs, when the builder set one.
    pub(crate) fn formatted(self) -> Self {
        let Some(format) = self.format else {
            return self;
        };

        match self.get_attribute("value") {
            Some(value) if !value.is_empty() => self.attribute("value", format.apply(&value)),
            _ => self,
        }
    }
}

impl Default for Input {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Input> for Element {
    fn from(input: Input) -> Self {
        input.element
    }
}

base_methods!(Input);
element_traits!(Input);
autofocus_methods!(Input);
autocomplete_methods!(Input);
disabled_methods!(Input);
length_methods!(Input);
name_methods!(Input);
placeholder_methods!(Input);
readonly_methods!(Input);
required_methods!(Input);
type_methods!(Input);
value_methods!(Input);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_has_the_attributes_of_a_field() {
        let input = Input::new()
            .type_("text")
            .name("name")
            .value("Taylor")
            .placeholder("Name")
            .minlength(2)
            .maxlength(40)
            .size(20)
            .autocomplete("name")
            .autofocus()
            .required()
            .readonly()
            .disabled();

        assert_eq!(
            input.to_string(),
            r#"<input type="text" name="name" value="Taylor" placeholder="Name" minlength="2" maxlength="40" size="20" autocomplete="name" autofocus required readonly disabled="disabled">"#
        );
    }

    #[test]
    fn the_switches_can_be_turned_off_again() {
        let input = Input::new()
            .autofocus()
            .required()
            .readonly()
            .disabled()
            .checked()
            .autofocus_if(false)
            .required_if(false)
            .readonly_if(false)
            .disabled_if(false)
            .checked_if(false);

        assert_eq!(input.to_string(), "<input>");

        let input = Input::new()
            .autofocus_if(true)
            .required_if(true)
            .readonly_if(true)
            .disabled_if(true)
            .checked_if(true);

        assert_eq!(
            input.to_string(),
            r#"<input autofocus required readonly disabled="disabled" checked="checked">"#
        );
        assert_eq!(Input::new().checked().unchecked().to_string(), "<input>");
    }

    #[test]
    fn a_number_field_has_limits() {
        assert_eq!(
            Input::new()
                .type_("number")
                .min(0)
                .max(10)
                .step(0.5)
                .to_string(),
            r#"<input type="number" min="0" max="10" step="0.5">"#
        );
    }

    #[test]
    fn a_starting_value_gives_way_to_old_input() {
        let fresh = Input::new().value("model").initial("start");
        assert_eq!(fresh.get_attribute("value").as_deref(), Some("start"));

        let mut returned = Input::new().value("typed");
        returned.decided = true;

        let returned = returned.initial("start").initially_checked(true);
        assert_eq!(returned.get_attribute("value").as_deref(), Some("typed"));
        assert!(!returned.has_attribute("checked"));

        assert!(
            Input::new()
                .initially_checked(true)
                .has_attribute("checked")
        );
        assert!(
            !Input::new()
                .checked()
                .initially_checked(false)
                .has_attribute("checked")
        );
    }

    #[test]
    fn a_date_input_formats_its_starting_value() {
        let mut date = Input::new().type_("date");
        date.format = Some(Format::Date);

        assert_eq!(
            date.clone().initial("2026-10-05T14:30:00Z").to_string(),
            r#"<input type="date" value="2026-10-05">"#
        );
        assert_eq!(
            date.clone().initial("soon").to_string(),
            r#"<input type="date" value="soon">"#
        );
        // `value` is written as it's given.
        assert_eq!(
            date.clone().value("2026-10-05T14:30:00Z").to_string(),
            r#"<input type="date" value="2026-10-05T14:30:00Z">"#
        );
        assert_eq!(
            date.value("2026-10-05T14:30:00Z").formatted().to_string(),
            r#"<input type="date" value="2026-10-05">"#
        );
    }

    #[test]
    fn an_input_holds_nothing() {
        assert!(Input::new().is_void_element());
        assert_eq!(Input::new().close().as_str(), "");
        assert_eq!(Input::default(), Input::new());
    }
}
