//! The `<select>` element, its options and its groups of options.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde_json::Value;

use crate::values::{self, IntoValues};
use crate::{Child, Element};

element_type! {
    /// One choice of a [`Select`], `<option>`.
    ///
    /// ```
    /// use laravel_html::OptionElement;
    ///
    /// let option = OptionElement::new().value("ae").text("United Arab Emirates").selected();
    ///
    /// assert_eq!(
    ///     option.to_string(),
    ///     r#"<option value="ae" selected="selected">United Arab Emirates</option>"#
    /// );
    /// ```
    ///
    /// You only need this type for an option that has something special about it, such as a
    /// disabled one. [`Select::options`] makes plain options from pairs of a value and a text.
    OptionElement => "option"
}
base_methods!(OptionElement);
content_methods!(OptionElement);
element_traits!(OptionElement);
disabled_methods!(OptionElement);
value_methods!(OptionElement);

impl OptionElement {
    /// Selects the option.
    pub fn selected(self) -> Self {
        self.attribute("selected", "selected")
    }

    /// Selects the option when the condition holds, and unselects it when it doesn't.
    pub fn selected_if(self, condition: bool) -> Self {
        if condition {
            self.selected()
        } else {
            self.unselected()
        }
    }

    /// Unselects the option.
    pub fn unselected(self) -> Self {
        self.forget_attribute("selected")
    }
}

element_type! {
    /// A group of options with a caption, `<optgroup>`.
    ///
    /// ```
    /// use laravel_html::{Optgroup, OptionElement};
    ///
    /// let cats = Optgroup::new()
    ///     .label("Cats")
    ///     .child(OptionElement::new().value("leopard").text("Leopard"));
    ///
    /// assert_eq!(
    ///     cats.to_string(),
    ///     r#"<optgroup label="Cats"><option value="leopard">Leopard</option></optgroup>"#
    /// );
    /// ```
    ///
    /// [`Select::optgroup`] makes a group from a caption and pairs of a value and a text.
    Optgroup => "optgroup"
}
base_methods!(Optgroup);
content_methods!(Optgroup);
element_traits!(Optgroup);
disabled_methods!(Optgroup);

impl Optgroup {
    /// Sets the group's caption.
    pub fn label(self, label: impl ToString) -> Self {
        self.attribute("label", label)
    }
}

/// A list of choices, `<select>`.
///
/// ```
/// use laravel_html::Select;
///
/// let size = Select::new()
///     .name("size")
///     .options([("s", "Small"), ("m", "Medium"), ("l", "Large")])
///     .placeholder("Choose a size")
///     .value("m");
///
/// assert_eq!(
///     size.to_string(),
///     concat!(
///         r#"<select name="size">"#,
///         r#"<option value>Choose a size</option>"#,
///         r#"<option value="s">Small</option>"#,
///         r#"<option value="m" selected="selected">Medium</option>"#,
///         r#"<option value="l">Large</option>"#,
///         "</select>"
///     )
/// );
/// ```
///
/// The selection is worked out when the select is rendered, so [`value`](Self::value),
/// [`options`](Self::options), [`placeholder`](Self::placeholder) and
/// [`multiple`](Self::multiple) can be called in any order. The placeholder is selected when
/// nothing else is.
///
/// As with an [`Input`](crate::Input), a select the [builder](crate::Builder) makes is already
/// filled in from old input or the model. [`initial`](Self::initial) sets the selection it
/// starts with, which what the visitor chose replaces, and [`value`](Self::value) sets the
/// selection always.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "an element does nothing until it's rendered or put inside another element"]
pub struct Select {
    pub(crate) element: Element,
    selected: Option<Vec<String>>,
    placeholder: Option<String>,
    /// Whether the form that came back decided the selection, which the starting value then
    /// leaves alone.
    pub(crate) decided: bool,
}

impl Select {
    /// Creates a `<select>` with no attributes and no options.
    pub fn new() -> Self {
        Self {
            element: Element::with_tag("select"),
            selected: None,
            placeholder: None,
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
        Cow::Owned(self.build())
    }

    /// Adds options, from pairs of a value and the text to show.
    ///
    /// The pairs may be an array, a `Vec`, a slice or a `BTreeMap`. A JSON value works too: a
    /// map of values to texts, in which a map inside the map is a group of options, or a list
    /// of pairs, of texts, or of maps with a `value` and a `text`.
    pub fn options(self, options: impl IntoSelectItems) -> Self {
        self.child(options.into_select_items())
    }

    /// Adds a group of options with a caption.
    pub fn optgroup(self, label: impl ToString, options: impl IntoSelectItems) -> Self {
        self.child(
            Optgroup::new()
                .label(label)
                .child(options.into_select_items()),
        )
    }

    /// Puts an option with an empty value before the others, to show while nothing is chosen.
    pub fn placeholder(mut self, text: impl ToString) -> Self {
        self.placeholder = Some(text.to_string());
        self
    }

    /// Selects the options with these values, whatever old input or the model say. A select
    /// that isn't [`multiple`](Self::multiple) takes the first value only.
    pub fn value(mut self, value: impl IntoValues) -> Self {
        self.selected = Some(value.into_values());
        self
    }

    /// Sets the selection the select starts with.
    ///
    /// It replaces a selection the builder took from the model. It doesn't replace what the
    /// visitor chose: when the form came back with the field, what was sent stays.
    pub fn initial(self, value: impl IntoValues) -> Self {
        if self.decided {
            self
        } else {
            self.value(value)
        }
    }

    /// Lets the visitor choose several options. When the select has a name, `[]` is added to
    /// it, so that the form sends a list.
    pub fn multiple(self) -> Self {
        let name = self
            .get_attribute("name")
            .filter(|name| !name.is_empty() && !name.ends_with("[]"));

        let select = self.flag("multiple");

        match name {
            Some(name) => select.attribute("name", format!("{name}[]")),
            None => select,
        }
    }

    /// The element with the selection and the placeholder worked out.
    fn build(&self) -> Element {
        let mut element = self.element.clone();

        if let Some(selected) = &self.selected {
            let selected = if element.attributes.has("multiple") {
                selected.as_slice()
            } else {
                &selected[..selected.len().min(1)]
            };

            select(&mut element.children, selected);
        }

        if let Some(placeholder) = &self.placeholder {
            let option = OptionElement::new()
                .value("")
                .text(placeholder)
                .selected_if(!has_selection(&element.children));

            element.children.insert(0, option.into());
        }

        element
    }
}

/// Mark the options whose values are selected, and unmark the others.
fn select(children: &mut [Child], selected: &[String]) {
    for child in children {
        let Child::Element(element) = child else {
            continue;
        };

        if element.tag.eq_ignore_ascii_case("optgroup") {
            select(&mut element.children, selected);
        } else if element.tag.eq_ignore_ascii_case("option") {
            if selected.contains(&value_of(element)) {
                element.attributes.set("selected", String::from("selected"));
            } else {
                element.attributes.remove("selected");
            }
        }
    }
}

/// An option's value: its `value` attribute, or its text when it has none.
fn value_of(option: &Element) -> String {
    option.attributes.get("value").unwrap_or_else(|| {
        option
            .children
            .iter()
            .filter_map(|child| match child {
                Child::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    })
}

fn has_selection(children: &[Child]) -> bool {
    children.iter().any(|child| match child {
        Child::Element(element) if element.tag.eq_ignore_ascii_case("optgroup") => {
            has_selection(&element.children)
        }
        Child::Element(element) => element.attributes.has("selected"),
        _ => false,
    })
}

impl Default for Select {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Select> for Element {
    fn from(select: Select) -> Self {
        select.build()
    }
}

base_methods!(Select);
content_methods!(Select);
element_traits!(Select);
autofocus_methods!(Select);
autocomplete_methods!(Select);
disabled_methods!(Select);
name_methods!(Select);
required_methods!(Select);
readonly_methods!(Select);

/// The options a [`Select`] is given.
///
/// ```
/// use std::collections::BTreeMap;
///
/// use laravel_html::Select;
/// use serde_json::json;
///
/// // Pairs of a value and a text, in the order you write them.
/// let pairs = Select::new().options([("1", "One"), ("2", "Two")]);
///
/// // A map, in the order of its keys.
/// let map = Select::new().options(BTreeMap::from([(1, "One"), (2, "Two")]));
///
/// // JSON, where a map inside the map is a group of options.
/// let json = Select::new().options(json!({ "Numbers": { "1": "One", "2": "Two" } }));
///
/// let options = r#"<option value="1">One</option><option value="2">Two</option>"#;
///
/// assert_eq!(pairs.to_string(), format!("<select>{options}</select>"));
/// assert_eq!(map.to_string(), format!("<select>{options}</select>"));
/// assert_eq!(
///     json.to_string(),
///     format!(r#"<select><optgroup label="Numbers">{options}</optgroup></select>"#)
/// );
/// ```
///
/// A JSON map keeps the order it was written in only when `serde_json` is built with its
/// `preserve_order` feature. When the order matters, give a list of pairs.
pub trait IntoSelectItems {
    /// The options and groups of options, as elements.
    fn into_select_items(self) -> Vec<Child>;
}

fn option(value: impl ToString, text: impl ToString) -> Child {
    OptionElement::new().value(value).text(text).into()
}

impl IntoSelectItems for () {
    fn into_select_items(self) -> Vec<Child> {
        Vec::new()
    }
}

impl<T: IntoSelectItems> IntoSelectItems for Option<T> {
    fn into_select_items(self) -> Vec<Child> {
        self.map(IntoSelectItems::into_select_items)
            .unwrap_or_default()
    }
}

impl<V: ToString, T: ToString, const N: usize> IntoSelectItems for [(V, T); N] {
    fn into_select_items(self) -> Vec<Child> {
        self.into_iter()
            .map(|(value, text)| option(value, text))
            .collect()
    }
}

impl<V: ToString, T: ToString> IntoSelectItems for Vec<(V, T)> {
    fn into_select_items(self) -> Vec<Child> {
        self.into_iter()
            .map(|(value, text)| option(value, text))
            .collect()
    }
}

impl<V: ToString, T: ToString> IntoSelectItems for &[(V, T)] {
    fn into_select_items(self) -> Vec<Child> {
        self.iter()
            .map(|(value, text)| option(value.to_string(), text.to_string()))
            .collect()
    }
}

impl<V: ToString, T: ToString> IntoSelectItems for BTreeMap<V, T> {
    fn into_select_items(self) -> Vec<Child> {
        self.into_iter()
            .map(|(value, text)| option(value, text))
            .collect()
    }
}

impl IntoSelectItems for &Value {
    fn into_select_items(self) -> Vec<Child> {
        match self {
            Value::Object(entries) => entries
                .iter()
                .filter_map(|(key, value)| match value {
                    Value::Object(_) | Value::Array(_) => Some(
                        Optgroup::new()
                            .label(key)
                            .child(value.into_select_items())
                            .into(),
                    ),
                    value => values::text(value).map(|text| option(key, text)),
                })
                .collect(),
            Value::Array(items) => items.iter().filter_map(item).collect(),
            _ => Vec::new(),
        }
    }
}

impl IntoSelectItems for Value {
    fn into_select_items(self) -> Vec<Child> {
        (&self).into_select_items()
    }
}

/// One item of a JSON list of options: a pair of a value and a text, a map with a `value` and
/// a `text` (or a `label` and its `options`, for a group), or a text that is its own value.
fn item(item: &Value) -> Option<Child> {
    match item {
        Value::Array(pair) => match pair.as_slice() {
            [value, text] => Some(option(values::text(value)?, values::text(text)?)),
            _ => None,
        },
        Value::Object(fields) => {
            let label = fields.get("label").and_then(values::text);

            if let Some(options) = fields.get("options") {
                return Some(
                    Optgroup::new()
                        .label(label.unwrap_or_default())
                        .child(options.into_select_items())
                        .into(),
                );
            }

            let value = fields.get("value").and_then(values::text)?;
            let text = fields
                .get("text")
                .and_then(values::text)
                .or(label)
                .unwrap_or_else(|| value.clone());

            Some(option(value, text))
        }
        value => values::text(value).map(|text| option(&text, &text)),
    }
}

/// Options that are already elements, as the template functions make them.
#[derive(Debug)]
pub(crate) struct Items(pub(crate) Vec<Child>);

impl IntoSelectItems for Items {
    fn into_select_items(self) -> Vec<Child> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const OPTIONS: [(&str, &str); 3] = [
        ("value1", "text1"),
        ("value2", "text2"),
        ("value3", "text3"),
    ];

    #[test]
    fn an_empty_select_renders_its_tags() {
        assert_eq!(Select::new().to_string(), "<select></select>");
        assert_eq!(Select::default(), Select::new());
    }

    #[test]
    fn options_come_from_pairs() {
        assert_eq!(
            Select::new().options([("value1", "text1")]).to_string(),
            r#"<select><option value="value1">text1</option></select>"#
        );
        assert_eq!(
            Select::new().options(vec![(1, "One")]).to_string(),
            r#"<select><option value="1">One</option></select>"#
        );
        assert_eq!(
            Select::new().options([(1, "One")].as_slice()).to_string(),
            r#"<select><option value="1">One</option></select>"#
        );
        assert_eq!(Select::new().options(()).to_string(), "<select></select>");
        assert_eq!(
            Select::new().options(None::<Vec<(i32, i32)>>).to_string(),
            "<select></select>"
        );
    }

    #[test]
    fn a_value_selects_its_option() {
        assert_eq!(
            Select::new().options(OPTIONS).value("value2").to_string(),
            concat!(
                "<select>",
                r#"<option value="value1">text1</option>"#,
                r#"<option value="value2" selected="selected">text2</option>"#,
                r#"<option value="value3">text3</option>"#,
                "</select>"
            )
        );
    }

    #[test]
    fn the_value_can_be_given_before_the_options() {
        assert_eq!(
            Select::new().value("value2").options(OPTIONS),
            Select::new().options(OPTIONS).value("value2")
        );
        assert_eq!(
            Select::new().value("value2").options(OPTIONS).to_string(),
            Select::new().options(OPTIONS).value("value2").to_string()
        );
    }

    #[test]
    fn values_that_look_alike_are_not_the_same() {
        let select = Select::new()
            .options([("0", "0"), ("2", "2"), ("+2", "+2")])
            .value("+2");

        assert_eq!(
            select.to_string(),
            concat!(
                "<select>",
                r#"<option value="0">0</option>"#,
                r#"<option value="2">2</option>"#,
                r#"<option value="+2" selected="selected">+2</option>"#,
                "</select>"
            )
        );
    }

    #[test]
    fn a_placeholder_is_selected_while_nothing_else_is() {
        assert_eq!(
            Select::new()
                .options([("value1", "text1")])
                .placeholder("Placeholder")
                .to_string(),
            concat!(
                "<select>",
                r#"<option value selected="selected">Placeholder</option>"#,
                r#"<option value="value1">text1</option>"#,
                "</select>"
            )
        );
        assert_eq!(
            Select::new()
                .placeholder("Placeholder")
                .options([("value1", "text1")])
                .value("value1")
                .to_string(),
            concat!(
                "<select>",
                r#"<option value>Placeholder</option>"#,
                r#"<option value="value1" selected="selected">text1</option>"#,
                "</select>"
            )
        );
    }

    #[test]
    fn a_placeholder_isnt_selected_when_an_option_in_a_group_is() {
        let select = Select::new()
            .optgroup("Cats", [("leopard", "Leopard")])
            .placeholder("Choose")
            .value("leopard");

        assert!(
            select
                .to_string()
                .starts_with("<select><option value>Choose</option>")
        );
    }

    #[test]
    fn a_multiple_select_takes_several_values_and_sends_a_list() {
        assert_eq!(
            Select::new().options(OPTIONS).multiple().to_string(),
            concat!(
                "<select multiple>",
                r#"<option value="value1">text1</option>"#,
                r#"<option value="value2">text2</option>"#,
                r#"<option value="value3">text3</option>"#,
                "</select>"
            )
        );
        assert_eq!(
            Select::new().name("foo").multiple().to_string(),
            r#"<select name="foo[]" multiple></select>"#
        );
        assert_eq!(
            Select::new().name("foo[]").multiple().to_string(),
            r#"<select name="foo[]" multiple></select>"#
        );

        let select = Select::new()
            .options(OPTIONS)
            .value(["value1", "value3"])
            .multiple();

        assert_eq!(
            select.to_string(),
            concat!(
                "<select multiple>",
                r#"<option value="value1" selected="selected">text1</option>"#,
                r#"<option value="value2">text2</option>"#,
                r#"<option value="value3" selected="selected">text3</option>"#,
                "</select>"
            )
        );
        assert_eq!(
            Select::new()
                .options(OPTIONS)
                .multiple()
                .value("value3")
                .to_string()
                .matches("selected=")
                .count(),
            1
        );
    }

    #[test]
    fn a_single_select_takes_the_first_value_only() {
        let select = Select::new().options(OPTIONS).value(["value3", "value1"]);

        assert_eq!(select.to_string().matches("selected=").count(), 1);
        assert!(
            select
                .to_string()
                .contains(r#"<option value="value3" selected="selected">"#)
        );
    }

    #[test]
    fn options_can_be_grouped() {
        let select = Select::new()
            .optgroup("Cats", [("leopard", "Leopard")])
            .optgroup("Dogs", [("spaniel", "Spaniel")])
            .value("leopard");

        assert_eq!(
            select.to_string(),
            concat!(
                "<select>",
                r#"<optgroup label="Cats"><option value="leopard" selected="selected">Leopard</option></optgroup>"#,
                r#"<optgroup label="Dogs"><option value="spaniel">Spaniel</option></optgroup>"#,
                "</select>"
            )
        );
    }

    #[test]
    fn a_value_replaces_what_the_options_say_themselves() {
        let select = Select::new()
            .child(OptionElement::new().value("a").text("A").selected())
            .child(OptionElement::new().value("b").text("B"));

        assert!(
            select
                .to_string()
                .contains(r#"<option value="a" selected="selected">"#)
        );

        let select = select.value("b");

        assert_eq!(
            select.to_string(),
            r#"<select><option value="a">A</option><option value="b" selected="selected">B</option></select>"#
        );
    }

    #[test]
    fn an_option_without_a_value_is_known_by_its_text() {
        let select = Select::new()
            .child(OptionElement::new().text("Red"))
            .child(OptionElement::new().text("Blue"))
            .value("Blue");

        assert_eq!(
            select.to_string(),
            r#"<select><option>Red</option><option selected="selected">Blue</option></select>"#
        );
    }

    #[test]
    fn a_starting_selection_gives_way_to_old_input() {
        let fresh = Select::new()
            .options(OPTIONS)
            .value("value1")
            .initial("value2");
        assert!(
            fresh
                .to_string()
                .contains(r#"<option value="value2" selected="selected">"#)
        );

        let mut returned = Select::new().options(OPTIONS).value("value1");
        returned.decided = true;

        assert!(
            returned
                .initial("value2")
                .to_string()
                .contains(r#"<option value="value1" selected="selected">"#)
        );
    }

    #[test]
    fn a_select_has_the_attributes_of_a_field() {
        let select = Select::new()
            .name("s")
            .autofocus()
            .autocomplete(false)
            .disabled()
            .required()
            .readonly();

        assert_eq!(
            select.to_string(),
            r#"<select name="s" autofocus autocomplete="off" disabled="disabled" required readonly></select>"#
        );
        assert_eq!(
            Select::new()
                .disabled()
                .disabled_if(false)
                .required()
                .required_if(false)
                .autofocus()
                .autofocus_if(false)
                .readonly()
                .readonly_if(false)
                .to_string(),
            "<select></select>"
        );
    }

    #[test]
    fn json_options_can_be_maps_lists_and_groups() {
        let grouped = json!({ "Cats": { "leopard": "Leopard" }, "none": "None" });
        let html = Select::new().options(&grouped).to_string();

        assert!(html.contains(
            r#"<optgroup label="Cats"><option value="leopard">Leopard</option></optgroup>"#
        ));
        assert!(html.contains(r#"<option value="none">None</option>"#));

        let list = json!([
            ["1", "One"],
            { "value": 2, "text": "Two" },
            { "value": 3, "label": "Three" },
            { "value": "4" },
            "Five",
            6,
            { "label": "More", "options": [["7", "Seven"]] },
            ["too", "many", "items"],
            { "text": "no value" },
            null
        ]);

        assert_eq!(
            Select::new().options(list).to_string(),
            concat!(
                "<select>",
                r#"<option value="1">One</option>"#,
                r#"<option value="2">Two</option>"#,
                r#"<option value="3">Three</option>"#,
                r#"<option value="4">4</option>"#,
                r#"<option value="Five">Five</option>"#,
                r#"<option value="6">6</option>"#,
                r#"<optgroup label="More"><option value="7">Seven</option></optgroup>"#,
                "</select>"
            )
        );
        assert_eq!(
            Select::new().options(json!("text")).to_string(),
            "<select></select>"
        );
    }

    #[test]
    fn options_and_groups_have_their_own_attributes() {
        assert_eq!(
            OptionElement::new()
                .value(1)
                .text("One")
                .disabled()
                .selected()
                .unselected()
                .selected_if(true)
                .to_string(),
            r#"<option value="1" disabled="disabled" selected="selected">One</option>"#
        );
        assert_eq!(
            OptionElement::new()
                .selected()
                .selected_if(false)
                .to_string(),
            "<option></option>"
        );
        assert_eq!(
            Optgroup::new().label("G").disabled().to_string(),
            r#"<optgroup label="G" disabled="disabled"></optgroup>"#
        );
    }

    #[test]
    fn opening_a_select_writes_its_options() {
        let select = Select::new().options([("a", "A")]).value("a");

        assert_eq!(
            select.open().as_str(),
            r#"<select><option value="a" selected="selected">A</option>"#
        );
        assert_eq!(select.close().as_str(), "</select>");

        let element: Element = select.into();
        assert_eq!(
            element.to_string(),
            r#"<select><option value="a" selected="selected">A</option></select>"#
        );
    }
}
