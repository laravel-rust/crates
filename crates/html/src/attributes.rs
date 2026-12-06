//! An element's attributes and classes.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use crate::escape::escape_into;

/// The attributes of an element: its classes first, then every other attribute in the order
/// it was first set.
///
/// Elements keep their attributes in one of these, and you may use it on its own to write the
/// attributes of a tag you type yourself:
///
/// ```
/// use laravel_html::Attributes;
///
/// let attributes = Attributes::new()
///     .class("btn")
///     .class([("btn-primary", true), ("disabled", false)])
///     .attribute("data-id", 7)
///     .flag("hidden");
///
/// assert_eq!(
///     attributes.to_string(),
///     r#"class="btn btn-primary" data-id="7" hidden"#
/// );
/// ```
///
/// A value is escaped when it's written. An attribute whose value is empty is written as its
/// name alone, which is how HTML writes boolean attributes such as `required`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attributes {
    classes: Vec<String>,
    entries: Vec<(String, String)>,
}

impl Attributes {
    /// No attributes.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            classes: Vec::new(),
            entries: Vec::new(),
        }
    }

    /// Sets an attribute, replacing the value it had. Setting `class` adds classes instead.
    ///
    /// A name that can't be an attribute's name (one with a space, a quote, `<`, `>`, `/` or
    /// `=` in it) is left out, so that a name can never open another attribute.
    #[must_use]
    pub fn attribute(mut self, name: &str, value: impl ToString) -> Self {
        self.set(name, value.to_string());
        self
    }

    /// Sets an attribute that has no value, such as `required` or `hidden`.
    #[must_use]
    pub fn flag(mut self, name: &str) -> Self {
        self.set(name, String::new());
        self
    }

    /// Adds classes. A class that is already there isn't added twice.
    #[must_use]
    pub fn class(mut self, classes: impl IntoClasses) -> Self {
        self.add_classes(classes.into_classes());
        self
    }

    /// Removes an attribute. Removing `class` removes every class.
    #[must_use]
    pub fn forget(mut self, name: &str) -> Self {
        self.remove(name);
        self
    }

    /// The value of an attribute, or `None` when it isn't set. `class` gives the classes
    /// joined by spaces.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        if name == "class" {
            return (!self.classes.is_empty()).then(|| self.classes.join(" "));
        }

        self.entries
            .iter()
            .find(|(existing, _)| existing == name)
            .map(|(_, value)| value.clone())
    }

    /// Whether an attribute is set.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        if name == "class" {
            return !self.classes.is_empty();
        }

        self.entries.iter().any(|(existing, _)| existing == name)
    }

    /// The classes, in the order they were added.
    #[must_use]
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// Whether there are no attributes and no classes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.entries.is_empty()
    }

    pub(crate) fn set(&mut self, name: &str, value: String) {
        if name == "class" {
            self.add_classes(value.into_classes());
            return;
        }

        if !is_attribute_name(name) {
            return;
        }

        match self
            .entries
            .iter_mut()
            .find(|(existing, _)| existing == name)
        {
            Some((_, existing)) => *existing = value,
            None => self.entries.push((name.to_owned(), value)),
        }
    }

    pub(crate) fn remove(&mut self, name: &str) {
        if name == "class" {
            self.classes.clear();
            return;
        }

        self.entries.retain(|(existing, _)| existing != name);
    }

    pub(crate) fn add_classes(&mut self, classes: Vec<String>) {
        for class in classes {
            if !self.classes.contains(&class) {
                self.classes.push(class);
            }
        }
    }

    pub(crate) fn write(&self, markup: &mut String) {
        let mut first = true;
        let mut separate = |markup: &mut String| {
            if !std::mem::take(&mut first) {
                markup.push(' ');
            }
        };

        if !self.classes.is_empty() {
            separate(markup);
            markup.push_str("class=\"");
            escape_into(&self.classes.join(" "), markup);
            markup.push('"');
        }

        for (name, value) in &self.entries {
            separate(markup);
            markup.push_str(name);

            if !value.is_empty() {
                markup.push_str("=\"");
                escape_into(value, markup);
                markup.push('"');
            }
        }
    }
}

impl fmt::Display for Attributes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut markup = String::new();
        self.write(&mut markup);

        f.write_str(&markup)
    }
}

/// Whether a name can be written as an attribute's name without changing the tag around it.
pub(crate) fn is_attribute_name(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '"' | '\'' | '<' | '>' | '/' | '=')
        })
}

/// What [`class`](crate::Element::class) accepts: one class, several classes in one text, a
/// list of them, or classes that are switched on and off.
///
/// ```
/// use laravel_html::Div;
///
/// let active = true;
///
/// assert_eq!(Div::new().class("card").to_string(), r#"<div class="card"></div>"#);
/// assert_eq!(Div::new().class("card wide").to_string(), r#"<div class="card wide"></div>"#);
/// assert_eq!(Div::new().class(["card", "wide"]).to_string(), r#"<div class="card wide"></div>"#);
/// assert_eq!(
///     Div::new().class([("card", true), ("active", active), ("muted", !active)]).to_string(),
///     r#"<div class="card active"></div>"#
/// );
/// assert_eq!(Div::new().class(None::<&str>).to_string(), "<div></div>");
/// ```
pub trait IntoClasses {
    /// The classes to add, one name each.
    fn into_classes(self) -> Vec<String>;
}

impl IntoClasses for &str {
    fn into_classes(self) -> Vec<String> {
        self.split_whitespace().map(str::to_owned).collect()
    }
}

impl IntoClasses for String {
    fn into_classes(self) -> Vec<String> {
        self.as_str().into_classes()
    }
}

impl IntoClasses for &String {
    fn into_classes(self) -> Vec<String> {
        self.as_str().into_classes()
    }
}

impl IntoClasses for Cow<'_, str> {
    fn into_classes(self) -> Vec<String> {
        self.as_ref().into_classes()
    }
}

/// A class with a switch: it's added when the switch is on.
impl<T: IntoClasses> IntoClasses for (T, bool) {
    fn into_classes(self) -> Vec<String> {
        if self.1 {
            self.0.into_classes()
        } else {
            Vec::new()
        }
    }
}

impl<T: IntoClasses> IntoClasses for Option<T> {
    fn into_classes(self) -> Vec<String> {
        self.map(IntoClasses::into_classes).unwrap_or_default()
    }
}

impl<T: IntoClasses> IntoClasses for Vec<T> {
    fn into_classes(self) -> Vec<String> {
        self.into_iter()
            .flat_map(IntoClasses::into_classes)
            .collect()
    }
}

impl<T: IntoClasses, const N: usize> IntoClasses for [T; N] {
    fn into_classes(self) -> Vec<String> {
        self.into_iter()
            .flat_map(IntoClasses::into_classes)
            .collect()
    }
}

impl<T: IntoClasses + Clone> IntoClasses for &[T] {
    fn into_classes(self) -> Vec<String> {
        self.iter()
            .cloned()
            .flat_map(IntoClasses::into_classes)
            .collect()
    }
}

/// What [`style`](crate::Element::style) accepts: the style as text, or a list of properties
/// and their values.
///
/// ```
/// use laravel_html::Div;
///
/// assert_eq!(
///     Div::new().style("color: red").to_string(),
///     r#"<div style="color: red"></div>"#
/// );
/// assert_eq!(
///     Div::new().style([("color", "red"), ("margin", "0")]).to_string(),
///     r#"<div style="color: red; margin: 0"></div>"#
/// );
/// ```
pub trait IntoStyle {
    /// The value of the `style` attribute.
    fn into_style(self) -> String;
}

impl IntoStyle for &str {
    fn into_style(self) -> String {
        self.to_owned()
    }
}

impl IntoStyle for String {
    fn into_style(self) -> String {
        self
    }
}

impl IntoStyle for &String {
    fn into_style(self) -> String {
        self.clone()
    }
}

fn declarations<P: fmt::Display, V: fmt::Display>(
    declarations: impl IntoIterator<Item = (P, V)>,
) -> String {
    declarations
        .into_iter()
        .map(|(property, value)| format!("{property}: {value}"))
        .collect::<Vec<_>>()
        .join("; ")
}

impl<P: fmt::Display, V: fmt::Display, const N: usize> IntoStyle for [(P, V); N] {
    fn into_style(self) -> String {
        declarations(self)
    }
}

impl<P: fmt::Display, V: fmt::Display> IntoStyle for Vec<(P, V)> {
    fn into_style(self) -> String {
        declarations(self)
    }
}

impl<P: fmt::Display, V: fmt::Display> IntoStyle for &[(P, V)] {
    fn into_style(self) -> String {
        declarations(self.iter().map(|(property, value)| (property, value)))
    }
}

impl<P: fmt::Display, V: fmt::Display> IntoStyle for BTreeMap<P, V> {
    fn into_style(self) -> String {
        declarations(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_come_first_and_the_rest_keeps_its_order() {
        let attributes = Attributes::new()
            .attribute("id", "main")
            .class("a b")
            .attribute("data-x", 1)
            .class("b c");

        assert_eq!(
            attributes.to_string(),
            r#"class="a b c" id="main" data-x="1""#
        );
    }

    #[test]
    fn setting_an_attribute_again_replaces_its_value_in_place() {
        let attributes = Attributes::new()
            .attribute("id", "one")
            .attribute("title", "t")
            .attribute("id", "two");

        assert_eq!(attributes.to_string(), r#"id="two" title="t""#);
    }

    #[test]
    fn an_empty_value_writes_the_name_alone() {
        let attributes = Attributes::new().flag("required").attribute("value", "");

        assert_eq!(attributes.to_string(), "required value");
    }

    #[test]
    fn values_are_escaped() {
        let attributes = Attributes::new().attribute("title", r#"a "b" <c> & d's"#);

        assert_eq!(
            attributes.to_string(),
            r#"title="a &quot;b&quot; &lt;c&gt; &amp; d&#039;s""#
        );
    }

    #[test]
    fn the_class_attribute_adds_classes() {
        let attributes = Attributes::new().class("a").attribute("class", "b a");

        assert_eq!(attributes.get("class").as_deref(), Some("a b"));
        assert!(attributes.has("class"));
        assert_eq!(attributes.classes(), ["a", "b"]);
    }

    #[test]
    fn forgetting_removes_an_attribute_or_every_class() {
        let attributes = Attributes::new()
            .class("a")
            .attribute("id", "x")
            .forget("id")
            .forget("class")
            .forget("missing");

        assert!(attributes.is_empty());
        assert_eq!(attributes.to_string(), "");
        assert_eq!(attributes.get("id"), None);
        assert_eq!(attributes.get("class"), None);
    }

    #[test]
    fn a_name_that_could_open_another_attribute_is_left_out() {
        let attributes = Attributes::new()
            .attribute("x onclick=alert(1)", "1")
            .attribute("", "1")
            .attribute("a\"b", "1")
            .attribute("a>b", "1")
            .attribute("x-on:click.prevent", "go()")
            .attribute("@click", "go()");

        assert_eq!(
            attributes.to_string(),
            r#"x-on:click.prevent="go()" @click="go()""#
        );
    }

    #[test]
    fn switched_classes_are_added_only_when_on() {
        let classes = [("on", true), ("off", false)].into_classes();

        assert_eq!(classes, ["on"]);
        assert_eq!(
            vec![Some("a b"), None, Some("c")].into_classes(),
            ["a", "b", "c"]
        );
        assert_eq!(["a", "b"].as_slice().into_classes(), ["a", "b"]);
        assert_eq!(String::from(" a  b ").into_classes(), ["a", "b"]);
    }

    #[test]
    fn styles_are_joined_with_semicolons() {
        assert_eq!([("color", "red")].into_style(), "color: red");
        assert_eq!(
            vec![("width", 10), ("height", 20)].into_style(),
            "width: 10; height: 20"
        );
        assert_eq!(
            BTreeMap::from([("b", "2"), ("a", "1")]).into_style(),
            "a: 1; b: 2"
        );
        assert_eq!([("a", "1")].as_slice().into_style(), "a: 1");
    }
}
