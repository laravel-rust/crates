//! A chart turned into what its library expects, ready to be printed or sent.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::chart::{LOADER_COLOR, State};
use crate::{Error, Library, Size, adapters, json, size};

/// What the caller is going to do with the chart, which decides what is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    /// Print the element. The chart needs no data for that.
    Element,
    /// Print the script, which needs data or a URL. Raw JavaScript is welcome.
    Data,
    /// Send the labels and datasets as JSON, where raw JavaScript can't go.
    Json,
}

/// The spinner shown until the chart is drawn. `{color}` is replaced by the loader color.
const SPINNER: &str = concat!(
    r#"<svg width="38" height="38" viewBox="0 0 38 38" fill="none" stroke="{color}" stroke-width="3" aria-hidden="true">"#,
    r#"<circle cx="19" cy="19" r="16" stroke-opacity=".2"/>"#,
    r#"<path d="M35 19a16 16 0 0 0-16-16" stroke-linecap="round">"#,
    r#"<animateTransform attributeName="transform" type="rotate" from="0 19 19" to="360 19 19" dur="0.9s" repeatCount="indefinite"/>"#,
    r"</path></svg>",
);

/// The style of the element that covers the chart with the spinner.
const LOADER_STYLE: &str =
    "position:absolute;inset:0;display:flex;align-items:center;justify-content:center";

/// A chart in the format of its library: what the page's script, the view functions and a
/// front-end component work from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Spec {
    pub library: Library,
    pub id: String,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub labels: Vec<Value>,
    #[serde(default)]
    pub datasets: Vec<Value>,
    #[serde(default)]
    pub options: Map<String, Value>,
    #[serde(default)]
    pub extra: Map<String, Value>,
    #[serde(default)]
    pub height: Option<String>,
    #[serde(default)]
    pub width: Option<String>,
    #[serde(default)]
    pub loader: bool,
    #[serde(default)]
    pub loader_color: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub attributes: Vec<(String, String)>,
}

impl Spec {
    /// Turns what a chart was told into what its library expects.
    pub(crate) fn of(state: &State, need: Need) -> Result<Self, Error> {
        if let Some(problem) = &state.problem {
            return Err(problem.clone());
        }

        if !is_id(&state.id) {
            return Err(Error::InvalidId(state.id.clone()));
        }

        if need == Need::Data && state.datasets.is_empty() && state.url.is_none() {
            return Err(Error::NoData);
        }

        let resolved = adapters::resolve(state);

        if need == Need::Json {
            let raw = json::find_raw(&Value::Array(resolved.datasets.clone()), "datasets")
                .or_else(|| json::find_raw(&Value::Array(state.labels.clone()), "labels"));

            if let Some(path) = raw {
                return Err(Error::RawJavaScript(path));
            }
        }

        Ok(Self {
            library: state.library,
            id: state.id.clone(),
            kind: state.kind.clone(),
            labels: state.labels.clone(),
            datasets: resolved.datasets,
            options: resolved.options,
            extra: resolved.extra,
            height: state.height.css().map(str::to_owned),
            width: state.width.as_ref().and_then(Size::css).map(str::to_owned),
            loader: state.loader,
            loader_color: state.loader_color.clone(),
            url: state.url.clone(),
            attributes: state.attributes.clone(),
        })
    }

    /// The chart's element with its spinner.
    ///
    /// Nothing here is trusted, because a spec can also arrive from the data of a view: the id
    /// is checked, and sizes and colors are cleaned again before they are printed.
    pub(crate) fn container(&self) -> Result<String, Error> {
        if !is_id(&self.id) {
            return Err(Error::InvalidId(self.id.clone()));
        }

        let mut style = String::from("position:relative");
        if let Some(height) = self
            .height
            .as_deref()
            .map(Size::from)
            .as_ref()
            .and_then(Size::css)
        {
            style.push_str(";height:");
            style.push_str(height);
        }
        if let Some(width) = self
            .width
            .as_deref()
            .map(Size::from)
            .as_ref()
            .and_then(Size::css)
        {
            style.push_str(";width:");
            style.push_str(width);
        }

        let id = &self.id;
        let library = self.library.key();
        let spinner = self.loader.then(|| {
            let color = size::color(&self.loader_color);
            let color = if color.is_empty() {
                LOADER_COLOR
            } else {
                color.as_str()
            };

            SPINNER.replace("{color}", &escape(color))
        });

        // An inline `style` attribute is refused by a Content Security Policy that only
        // allows styles carrying the nonce, so with a nonce the styles go into a `<style>`.
        Ok(match (self.nonce(), spinner) {
            (None, None) => format!(
                r#"<div id="{id}" class="laravel-chart" data-chart="{library}" data-chart-state="loading" style="{style}"></div>"#,
                style = escape(&style),
            ),
            (None, Some(spinner)) => format!(
                r#"<div id="{id}" class="laravel-chart" data-chart="{library}" data-chart-state="loading" style="{style}"><div data-chart-loader style="{LOADER_STYLE}">{spinner}</div></div>"#,
                style = escape(&style),
            ),
            (Some(nonce), None) => format!(
                r#"<div id="{id}" class="laravel-chart" data-chart="{library}" data-chart-state="loading"><style nonce="{nonce}">#{id}{{{style}}}</style></div>"#,
                nonce = escape(&nonce),
            ),
            (Some(nonce), Some(spinner)) => format!(
                r#"<div id="{id}" class="laravel-chart" data-chart="{library}" data-chart-state="loading"><style nonce="{nonce}">#{id}{{{style}}}#{id}>[data-chart-loader]{{{LOADER_STYLE}}}</style><div data-chart-loader>{spinner}</div></div>"#,
                nonce = escape(&nonce),
            ),
        })
    }

    /// The script that draws the chart.
    pub(crate) fn script(&self) -> Result<String, Error> {
        if !is_id(&self.id) {
            return Err(Error::InvalidId(self.id.clone()));
        }

        let config = json!({
            "id": self.id,
            "library": self.library,
            "type": self.kind,
            "labels": self.labels,
            "datasets": self.datasets,
            "options": self.options,
            "extra": self.extra,
            "url": self.url,
        });

        let mut attributes = String::new();
        let mut has_nonce = false;
        for (name, value) in &self.attributes {
            if !is_attribute_name(name) {
                return Err(Error::InvalidAttribute(name.clone()));
            }
            has_nonce |= name.eq_ignore_ascii_case("nonce");
            attributes.push_str(&format!(r#" {name}="{}""#, escape(value)));
        }
        if !has_nonce && let Some(nonce) = request_nonce() {
            attributes.push_str(&format!(r#" nonce="{}""#, escape(&nonce)));
        }

        Ok(format!(
            "<script{attributes}>\n{runtime}\nLaravelCharts.mount(function(){{return {config};}});\n</script>",
            runtime = runtime(self.library),
            config = json::script(&config, "")?,
        ))
    }

    /// The element and the script inside a `<div data-charts>` that carries `attributes`. An
    /// attribute without a value is written as its name alone.
    pub(crate) fn render(&self, attributes: &[(String, Option<String>)]) -> Result<String, Error> {
        let mut wrapper = String::from("<div data-charts");
        for (name, value) in attributes {
            if !is_attribute_name(name) {
                return Err(Error::InvalidAttribute(name.clone()));
            }
            wrapper.push(' ');
            wrapper.push_str(name);
            if let Some(value) = value {
                wrapper.push_str(&format!(r#"="{}""#, escape(value)));
            }
        }

        Ok(format!(
            "{wrapper}>{}{}</div>",
            self.container()?,
            self.script()?
        ))
    }

    /// The nonce for the chart's styles: the one given to the script, or the request's.
    fn nonce(&self) -> Option<String> {
        self.attributes
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("nonce"))
            .map(|(_, value)| value.clone())
            .filter(|nonce| !nonce.is_empty())
            .or_else(request_nonce)
    }
}

/// The nonce of the request's Content Security Policy, when there is a request and it has one.
fn request_nonce() -> Option<String> {
    laravel::context::Context::current()?;

    laravel::view::csp_nonce().filter(|nonce| !nonce.is_empty())
}

/// Whether the text can be the id of a chart: a letter, then up to 63 letters, digits, `_`
/// and `-`. Such an id needs no escaping in HTML, in CSS or in JavaScript.
pub(crate) fn is_id(id: &str) -> bool {
    let mut characters = id.chars();

    id.len() <= 64
        && characters
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
}

/// Whether the text can be the name of an HTML attribute.
pub(crate) fn is_attribute_name(name: &str) -> bool {
    let mut characters = name.chars();

    characters.next().is_some_and(|first| {
        first.is_ascii_alphabetic() || first == '_' || first == ':' || first == '@'
    }) && characters.all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':' | '@')
    })
}

/// Escapes text for an attribute value or for the content of an element.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            character => escaped.push(character),
        }
    }
    escaped
}

/// The JavaScript every chart of a library needs: the shared part, then the adapter of the
/// library. Both define themselves only once per page, however many charts print them.
fn runtime(library: Library) -> &'static str {
    static RUNTIMES: OnceLock<Vec<String>> = OnceLock::new();

    let runtimes = RUNTIMES.get_or_init(|| {
        let core = compact(include_str!("../resources/js/core.js"));

        Library::ALL
            .into_iter()
            .map(|library| {
                let key = library.key();
                let adapter = compact(adapters::javascript(library));

                format!("{core}\nLaravelCharts.adapters.{key}||LaravelCharts.adapter(\"{key}\",{adapter});")
            })
            .collect()
    });

    let position = Library::ALL
        .iter()
        .position(|candidate| *candidate == library)
        .unwrap_or_default();

    &runtimes[position]
}

/// Drops the indentation, the empty lines and the lines that are comments.
fn compact(javascript: &str) -> String {
    javascript
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_a_letter_then_letters_digits_underscores_and_dashes() {
        for id in [
            "a",
            "sales",
            "sales_chart",
            "sales-2026",
            "Z9",
            &"a".repeat(64),
        ] {
            assert!(is_id(id), "{id}");
        }

        for id in [
            "",
            "9lives",
            "_x",
            "-x",
            "a b",
            "a.b",
            "a\"b",
            "a<b",
            "é",
            "a#b",
            "a:b",
            &"a".repeat(65),
        ] {
            assert!(!is_id(id), "{id}");
        }
    }

    #[test]
    fn attribute_names_are_names_and_nothing_more() {
        for name in [
            "class",
            "data-turbo-eval",
            "x-on:click",
            "@click",
            ":key",
            "aria-label",
            "nonce",
        ] {
            assert!(is_attribute_name(name), "{name}");
        }

        for name in [
            "", "a b", "a=b", "a\"", "on>click", "-x", "1a", "a/b", "a'b",
        ] {
            assert!(!is_attribute_name(name), "{name}");
        }
    }

    #[test]
    fn text_is_escaped_for_html() {
        assert_eq!(
            escape(r#"<a href="x" title='y'>&</a>"#),
            "&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;"
        );
    }

    #[test]
    fn the_javascript_of_every_library_is_safe_to_print_in_a_script() {
        for library in Library::ALL {
            let javascript = runtime(library);

            assert!(
                javascript.starts_with("(function (window, document) {"),
                "{library}"
            );
            assert!(
                javascript.contains(&format!("LaravelCharts.adapter(\"{}\",{{", library.key()))
            );
            assert!(javascript.contains(&format!("name: '{}'", library.name())));
            assert!(!javascript.to_lowercase().contains("</script"), "{library}");
            assert!(!javascript.contains("<!--"), "{library}");
            assert!(
                !javascript.contains("//"),
                "a comment is left in the script of {library}"
            );
            assert!(!javascript.contains("\n\n"));
        }
    }
}
