use std::fmt;
use std::sync::Arc;

use laravel::view::Html;

/// The text of an icon's file.
#[derive(Debug, Clone)]
pub(crate) enum Contents {
    /// Embedded in the binary.
    Static(&'static str),
    /// Read from a folder.
    Shared(Arc<str>),
}

impl Contents {
    fn as_str(&self) -> &str {
        match self {
            Self::Static(contents) => contents,
            Self::Shared(contents) => contents,
        }
    }
}

/// What to do to one attribute of the `<svg>` element. Changes apply in order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
    Set(String, String),
    Flag(String),
    Remove(String),
}

/// An icon that is ready to be written into a page.
///
/// [`svg`](crate::svg) finds the icon, and the methods here adjust its `<svg>` element before
/// it is rendered:
///
/// ```no_run
/// use laravel_icons::svg;
///
/// fn back_arrow() -> laravel::Result<String> {
///     let icon = svg("heroicon-o-arrow-left")?
///         .class("w-6 h-6")
///         .attr("aria-label", "Back");
///
///     Ok(icon.to_html())
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use = "an icon does nothing until it is rendered"]
pub struct Svg {
    name: String,
    contents: Contents,
    default_class: String,
    class: String,
    changes: Vec<Change>,
}

impl Svg {
    /// An icon with the classes and attributes its set and the configuration give every icon.
    pub(crate) fn new(
        name: String,
        contents: Contents,
        default_class: String,
        default_attributes: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        Self {
            name,
            contents,
            default_class,
            class: String::new(),
            changes: default_attributes
                .into_iter()
                .map(|(name, value)| Change::Set(name, value))
                .collect(),
        }
    }

    /// The icon's full name, such as `heroicon-o-arrow-left`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Add classes, after the default ones and any the icon's file has.
    pub fn class(mut self, class: impl AsRef<str>) -> Self {
        let class = class.as_ref().trim();

        if !class.is_empty() {
            if !self.class.is_empty() {
                self.class.push(' ');
            }

            self.class.push_str(class);
        }

        self
    }

    /// Set an attribute, replacing a default one or one the icon's file has.
    ///
    /// The value is escaped. A `class` attribute adds to the classes instead of replacing
    /// them, and a name that can't be an attribute name is ignored.
    pub fn attr(mut self, name: impl Into<String>, value: impl fmt::Display) -> Self {
        let name = name.into();

        if name == "class" {
            return self.class(value.to_string());
        }

        if is_attribute_name(&name) {
            self.changes.push(Change::Set(name, value.to_string()));
        }

        self
    }

    /// Set several attributes at once.
    pub fn attrs<I, K, V>(mut self, attributes: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: fmt::Display,
    {
        for (name, value) in attributes {
            self = self.attr(name, value);
        }

        self
    }

    /// Set the `id` attribute.
    pub fn id(self, id: impl fmt::Display) -> Self {
        self.attr("id", id)
    }

    /// Add an attribute without a value, such as `data-slot`.
    pub fn flag(mut self, name: impl Into<String>) -> Self {
        let name = name.into();

        if is_attribute_name(&name) && name != "class" {
            self.changes.push(Change::Flag(name));
        }

        self
    }

    /// Leave an attribute out, whether it is a default one or written in the icon's file.
    pub fn without(mut self, name: impl Into<String>) -> Self {
        self.changes.push(Change::Remove(name.into()));
        self
    }

    /// The icon as HTML: its `<svg>` element with the classes and attributes applied.
    #[must_use]
    pub fn to_html(&self) -> String {
        let source = self.contents.as_str();

        let Some(root) = Root::parse(source) else {
            // A file that isn't an SVG is refused when the icon is found, so this is only
            // reached by a file that changed since.
            return source.trim().to_owned();
        };

        // Each attribute as it will be written: its name, and its value already escaped. An
        // attribute without a value has none.
        let mut attributes: Vec<(&str, Option<String>)> = root
            .attributes
            .iter()
            .map(|(name, value)| (*name, value.map(|value| value.replace('"', "&quot;"))))
            .collect();

        let file_class = attributes
            .iter()
            .find(|(name, _)| *name == "class")
            .and_then(|(_, value)| value.clone())
            .unwrap_or_default();
        let class = [escape(&self.default_class), file_class, escape(&self.class)]
            .into_iter()
            .filter(|class| !class.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");

        if !class.is_empty() {
            put(&mut attributes, "class", Some(class));
        }

        for change in &self.changes {
            match change {
                Change::Set(name, value) => put(&mut attributes, name, Some(escape(value))),
                Change::Flag(name) => put(&mut attributes, name, None),
                Change::Remove(name) => attributes.retain(|(existing, _)| existing != name),
            }
        }

        let mut html = String::with_capacity(source.len() + 64);
        html.push_str("<svg");

        for (name, value) in &attributes {
            html.push(' ');
            html.push_str(name);

            if let Some(value) = value {
                html.push_str("=\"");
                html.push_str(value);
                html.push('"');
            }
        }

        if root.self_closing {
            html.push_str("/>");
        } else {
            html.push('>');
            html.push_str(root.rest.trim_end());
        }

        html
    }

    /// Whether the icon's file holds an `<svg>` element.
    pub(crate) fn is_svg(&self) -> bool {
        Root::parse(self.contents.as_str()).is_some()
    }
}

impl fmt::Display for Svg {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_html())
    }
}

impl From<Svg> for String {
    fn from(svg: Svg) -> Self {
        svg.to_html()
    }
}

/// An icon is markup you trust, so it can be passed to a view with `with_html`.
impl From<Svg> for Html {
    fn from(svg: Svg) -> Self {
        Self::raw(svg.to_html())
    }
}

/// Set an attribute where it already stands, or add it at the end.
fn put<'a>(attributes: &mut Vec<(&'a str, Option<String>)>, name: &'a str, value: Option<String>) {
    match attributes
        .iter_mut()
        .find(|(existing, _)| *existing == name)
    {
        Some(attribute) => attribute.1 = value,
        None => attributes.push((name, value)),
    }
}

/// Text made safe to stand inside a double-quoted attribute.
fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());

    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }

    escaped
}

/// Whether a name can be written as an attribute's name. HTML allows nearly anything, so
/// `x-on:click`, `@click` and `:class` pass. What can't be allowed is whatever would end the
/// name early and start something else.
pub(crate) fn is_attribute_name(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '"' | '\'' | '<' | '>' | '/' | '=')
        })
}

/// The opening `<svg ...>` tag of an icon's file, taken apart.
struct Root<'a> {
    /// Each attribute's name, and its value as written, without its quotes.
    attributes: Vec<(&'a str, Option<&'a str>)>,
    /// Whether the tag closes itself, as in `<svg/>`.
    self_closing: bool,
    /// Everything after the tag.
    rest: &'a str,
}

impl<'a> Root<'a> {
    fn parse(source: &'a str) -> Option<Self> {
        let mut rest = skip_prolog(source)?.strip_prefix("<svg")?;

        // `<svgfoo>` isn't an `<svg>` element.
        if !rest.starts_with(|next: char| next.is_whitespace() || next == '>' || next == '/') {
            return None;
        }

        let mut attributes = Vec::new();

        loop {
            rest = rest.trim_start();

            if let Some(after) = rest.strip_prefix("/>") {
                return Some(Self {
                    attributes,
                    self_closing: true,
                    rest: after,
                });
            }

            if let Some(after) = rest.strip_prefix('>') {
                return Some(Self {
                    attributes,
                    self_closing: false,
                    rest: after,
                });
            }

            let name_end =
                rest.find(|next: char| next.is_whitespace() || matches!(next, '=' | '>' | '/'))?;
            let name = &rest[..name_end];

            // A stray `/` or `=` would otherwise loop forever.
            if name.is_empty() {
                return None;
            }

            rest = rest[name_end..].trim_start();

            let Some(after_equals) = rest.strip_prefix('=') else {
                attributes.push((name, None));
                continue;
            };

            let after_equals = after_equals.trim_start();
            let (value, after) = match after_equals.chars().next()? {
                quote @ ('"' | '\'') => {
                    let quoted = &after_equals[1..];
                    let end = quoted.find(quote)?;

                    (&quoted[..end], &quoted[end + 1..])
                }
                _ => {
                    let end = after_equals
                        .find(|next: char| next.is_whitespace() || next == '>')
                        .unwrap_or(after_equals.len());

                    (&after_equals[..end], &after_equals[end..])
                }
            };

            attributes.push((name, Some(value)));
            rest = after;
        }
    }
}

/// What follows the XML declaration, comments and doctype that may come before `<svg>`.
fn skip_prolog(source: &str) -> Option<&str> {
    let mut rest = source.trim_start_matches('\u{feff}').trim_start();

    loop {
        let end = if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<!") {
            ">"
        } else {
            return Some(rest);
        };

        rest = rest[rest.find(end)? + end.len()..].trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARROW: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="1.5" stroke="currentColor" aria-hidden="true" data-slot="icon">
  <path stroke-linecap="round" stroke-linejoin="round" d="M10.5 19.5 3 12m0 0 7.5-7.5M3 12h18"/>
</svg>
"#;

    fn icon(contents: &'static str) -> Svg {
        Svg::new(
            "icon-test".to_owned(),
            Contents::Static(contents),
            String::new(),
            [],
        )
    }

    #[test]
    fn an_untouched_icon_is_its_file() {
        assert_eq!(icon(ARROW).to_html(), ARROW.trim_end());
        assert_eq!(icon(ARROW).to_string(), ARROW.trim_end());
        assert_eq!(icon(ARROW).name(), "icon-test");
    }

    #[test]
    fn classes_are_added_to_the_svg_element() {
        let html = icon(ARROW)
            .class("w-6 h-6")
            .class(" text-gray-500 ")
            .to_html();

        assert!(html.starts_with(
            r#"<svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="1.5" stroke="currentColor" aria-hidden="true" data-slot="icon" class="w-6 h-6 text-gray-500">"#
        ));
        assert!(html.ends_with("</svg>"));
        assert!(html.contains(r#"<path stroke-linecap="round""#));
    }

    #[test]
    fn default_classes_come_first_and_the_files_own_class_is_kept() {
        let svg = Svg::new(
            "icon-test".to_owned(),
            Contents::Static(r#"<svg class="from-file" viewBox="0 0 1 1"><path/></svg>"#),
            "icon icon-default".to_owned(),
            [],
        )
        .class("explicit");

        assert_eq!(
            svg.to_html(),
            r#"<svg class="icon icon-default from-file explicit" viewBox="0 0 1 1"><path/></svg>"#
        );
    }

    #[test]
    fn attributes_replace_the_files_own_and_new_ones_go_last() {
        let html = icon(r#"<svg width="24" height="24" viewBox="0 0 24 24"><path/></svg>"#)
            .attr("width", 16)
            .attr("height", 16)
            .id("settings-icon")
            .attr("style", "color: #555")
            .flag("data-foo")
            .to_html();

        assert_eq!(
            html,
            r#"<svg width="16" height="16" viewBox="0 0 24 24" id="settings-icon" style="color: #555" data-foo><path/></svg>"#
        );
    }

    #[test]
    fn defaults_apply_before_explicit_attributes() {
        let svg = Svg::new(
            "icon-test".to_owned(),
            Contents::Static(r#"<svg width="24"><path/></svg>"#),
            String::new(),
            [
                ("width".to_owned(), "50".to_owned()),
                ("height".to_owned(), "50".to_owned()),
            ],
        );

        assert_eq!(
            svg.clone().to_html(),
            r#"<svg width="50" height="50"><path/></svg>"#
        );
        assert_eq!(
            svg.attr("height", 20).to_html(),
            r#"<svg width="50" height="20"><path/></svg>"#
        );
    }

    #[test]
    fn attributes_can_be_left_out() {
        let html = icon(ARROW)
            .without("aria-hidden")
            .without("data-slot")
            .to_html();

        assert!(!html.contains("aria-hidden"));
        assert!(!html.contains("data-slot"));
        assert!(html.contains(r#"stroke="currentColor">"#));
    }

    #[test]
    fn values_are_escaped() {
        let html = icon("<svg><path/></svg>")
            .attr("aria-label", r#"Tom & "Jerry" <script>"#)
            .class(r#"a"b"#)
            .to_html();

        assert_eq!(
            html,
            r#"<svg class="a&quot;b" aria-label="Tom &amp; &quot;Jerry&quot; &lt;script&gt;"><path/></svg>"#
        );
    }

    #[test]
    fn a_class_attribute_adds_to_the_classes() {
        let html = icon(r#"<svg class="a"><path/></svg>"#)
            .attr("class", "b")
            .attrs([("class", "c"), ("id", "x")])
            .to_html();

        assert_eq!(html, r#"<svg class="a b c" id="x"><path/></svg>"#);
    }

    #[test]
    fn names_that_cant_be_attributes_are_ignored() {
        let html = icon("<svg><path/></svg>")
            .attr("on load", "x")
            .attr("a=b", "x")
            .attr(r#"x"y"#, "x")
            .attr("", "x")
            .flag("a>b")
            .attr("x-on:click", "open = true")
            .attr("@click", "go()")
            .attr(":class", "{ on: yes }")
            .to_html();

        assert_eq!(
            html,
            r#"<svg x-on:click="open = true" @click="go()" :class="{ on: yes }"><path/></svg>"#
        );
    }

    #[test]
    fn what_comes_before_the_svg_element_is_dropped() {
        let file = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- Made with a drawing tool -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg viewBox='0 0 1 1'>\n<circle r='1'/>\n</svg>\n";

        assert_eq!(
            icon(file).class("x").to_html(),
            "<svg viewBox=\"0 0 1 1\" class=\"x\">\n<circle r='1'/>\n</svg>"
        );
    }

    #[test]
    fn quotes_and_odd_spacing_in_the_tag_are_understood() {
        let file = "<svg\n  viewBox = '0 0 24 24'\n  data-title='say \"hi\"'\n  focusable=false hidden\n>\n<path d=\"M0 0 > 1\"/></svg>";

        assert_eq!(
            icon(file).attr("focusable", "true").to_html(),
            "<svg viewBox=\"0 0 24 24\" data-title=\"say &quot;hi&quot;\" focusable=\"true\" hidden>\n<path d=\"M0 0 > 1\"/></svg>"
        );
    }

    #[test]
    fn a_self_closing_svg_stays_self_closing() {
        assert_eq!(
            icon(r#"<svg viewBox="0 0 1 1"/>"#).class("x").to_html(),
            r#"<svg viewBox="0 0 1 1" class="x"/>"#
        );
        assert_eq!(icon("<svg/>").to_html(), "<svg/>");
        assert_eq!(
            icon("<svg></svg>").id("a").to_html(),
            r#"<svg id="a"></svg>"#
        );
    }

    #[test]
    fn files_that_arent_svg_are_recognized() {
        assert!(icon(ARROW).is_svg());
        assert!(icon("  <!-- hi --><svg/>").is_svg());
        assert!(!icon("").is_svg());
        assert!(!icon("<html><svg/></html>").is_svg());
        assert!(!icon("<svgfoo></svgfoo>").is_svg());
        assert!(!icon("<svg viewBox=\"0 0").is_svg());
        assert!(!icon("<svg =></svg>").is_svg());
        assert!(!icon("<!-- never closed <svg/>").is_svg());
    }
}
