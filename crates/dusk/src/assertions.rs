//! What assertion steps check, with Dusk's messages.

use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::error::{Error, Result};
use crate::run::{self, Run};

/// Pass when `condition` holds, or fail with `message`.
fn check(condition: bool, message: impl FnOnce() -> String) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Failed(message()))
    }
}

/// The URL as `assert_url_is` compares it, without its query string and fragment: from its
/// scheme, host, port and path, as Dusk builds it, or as it is when it has no host, such as
/// `about:blank`.
pub(crate) fn url_without_query(url: &Url) -> String {
    match url.host_str() {
        Some(host) => {
            let port = url
                .port()
                .map(|port| format!(":{port}"))
                .unwrap_or_default();
            format!("{}://{host}{port}{}", url.scheme(), url.path())
        }
        None => {
            let mut url = url.clone();
            url.set_query(None);
            url.set_fragment(None);
            url.to_string()
        }
    }
}

/// Whether `text` matches `pattern`, where `*` stands for any text, as in Dusk's URL
/// assertions.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let (mut star, mut resume) = (None, 0);

    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            resume = t;
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some(star) = star {
            p = star + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Whether two JavaScript values are equal as PHPUnit's `assertEquals` compares them: numbers
/// by value, everything else exactly.
fn loosely_equal(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Number(expected), Value::Number(actual)) => expected.as_f64() == actual.as_f64(),
        (Value::Number(number), Value::String(text))
        | (Value::String(text), Value::Number(number)) => {
            text.trim().parse::<f64>().ok() == number.as_f64()
        }
        _ => expected == actual,
    }
}

/// The tags whose `value` Dusk's `assertValue` reads.
const VALUE_TAGS: [&str; 9] = [
    "textarea", "select", "button", "input", "li", "meter", "option", "param", "progress",
];

impl Run {
    async fn title(&self) -> Result<String> {
        Ok(self
            .evaluate("document.title".to_owned())
            .await?
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    pub(crate) async fn assert_title(&self, title: &str) -> Result<()> {
        let actual = self.title().await?;
        check(actual == title, || {
            format!("Expected title [{title}] does not equal actual title [{actual}].")
        })
    }

    pub(crate) async fn assert_title_contains(&self, title: &str) -> Result<()> {
        let actual = self.title().await?;
        check(actual.contains(title), || {
            format!("Did not see expected text [{title}] within title [{actual}].")
        })
    }

    /// The text of the element `selector` matches, or the error that it matches nothing.
    async fn text_or_fail(&self, selector: &str) -> Result<String> {
        self.text_of(selector)
            .await?
            .ok_or_else(|| self.missing(selector))
    }

    pub(crate) async fn assert_see_in(
        &self,
        selector: &str,
        text: &str,
        ignore_case: bool,
    ) -> Result<()> {
        if text.is_empty() {
            return self.assert_see_nothing_in(selector).await;
        }
        let seen = self.text_or_fail(selector).await?;
        let found = if ignore_case {
            seen.to_lowercase().contains(&text.to_lowercase())
        } else {
            seen.contains(text)
        };
        check(found, || {
            format!(
                "Did not see expected text [{text}] within element [{}].",
                self.css(selector)
            )
        })
    }

    pub(crate) async fn assert_dont_see_in(
        &self,
        selector: &str,
        text: &str,
        ignore_case: bool,
    ) -> Result<()> {
        let seen = self.text_or_fail(selector).await?;
        let found = if ignore_case {
            seen.to_lowercase().contains(&text.to_lowercase())
        } else {
            seen.contains(text)
        };
        check(!found, || {
            format!(
                "Saw unexpected text [{text}] within element [{}].",
                self.css(selector)
            )
        })
    }

    pub(crate) async fn assert_see_anything_in(&self, selector: &str) -> Result<()> {
        let seen = self.text_or_fail(selector).await?;
        check(!seen.is_empty(), || {
            format!(
                "Saw unexpected text [''] within element [{}].",
                self.css(selector)
            )
        })
    }

    pub(crate) async fn assert_see_nothing_in(&self, selector: &str) -> Result<()> {
        let seen = self.text_or_fail(selector).await?;
        check(seen.is_empty(), || {
            format!(
                "Did not see expected text [''] within element [{}].",
                self.css(selector)
            )
        })
    }

    pub(crate) async fn count(&self, selector: &str) -> Result<usize> {
        let count = self
            .call(
                "return dusk.all(args.css).length;",
                &json!({ "css": self.css(selector) }),
            )
            .await?;
        Ok(count
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or_default())
    }

    pub(crate) async fn assert_count(&self, selector: &str, expected: usize) -> Result<()> {
        let count = self.count(selector).await?;
        check(count == expected, || {
            format!(
                "Expected element [{}] exactly {expected} times, but found it {count} times.",
                self.css(selector)
            )
        })
    }

    pub(crate) async fn assert_script(&self, expression: &str, expected: &Value) -> Result<()> {
        let script = if expression.trim_start().starts_with("return ") {
            expression.to_owned()
        } else {
            format!("return {expression}")
        };
        let actual = self.evaluate(crate::js::script(&script)).await?;
        check(loosely_equal(expected, &actual), || {
            format!(
                "JavaScript expression [{script}] mismatched: expected [{expected}], got [{actual}]."
            )
        })
    }

    pub(crate) async fn assert_source(&self, code: &str, has: bool) -> Result<()> {
        let source = self.source().await?;
        if has {
            check(source.contains(code), || {
                format!("Did not find expected source code [{code}].")
            })
        } else {
            check(!source.contains(code), || {
                format!("Found unexpected source code [{code}].")
            })
        }
    }

    pub(crate) async fn assert_see_link(&self, text: &str, see: bool) -> Result<()> {
        let seen = self.see_link(text).await?;
        if see {
            check(seen, || {
                format!(
                    "Did not see expected link [{text}] within [{}].",
                    self.root()
                )
            })
        } else {
            check(!seen, || {
                format!("Saw unexpected link [{text}] within [{}].", self.root())
            })
        }
    }

    /// What `field` holds: the value of an input or a text area, the text of anything else.
    pub(crate) async fn input_value(&self, field: &str) -> Result<String> {
        self.with_element(
            &run::typing(field),
            "return ['INPUT', 'TEXTAREA'].includes(element.tagName) ? String(element.value ?? '') : dusk.text(element);",
            json!({}),
        )
        .await?
        .ok_or_else(|| Error::failed(format!("Unable to locate field [{field}].")))
    }

    pub(crate) async fn assert_input_value(
        &self,
        field: &str,
        value: &str,
        equal: bool,
    ) -> Result<()> {
        let actual = self.input_value(field).await?;
        if equal {
            check(actual == value, || {
                format!(
                    "Expected value [{value}] for the [{field}] input does not equal the actual value [{actual}]."
                )
            })
        } else {
            check(actual != value, || {
                format!(
                    "Value [{value}] for the [{field}] input should not equal the actual value."
                )
            })
        }
    }

    fn input_selector(field: &str) -> String {
        let name = run::quote(field);
        format!("input[name='{name}'], textarea[name='{name}'], select[name='{name}']")
    }

    pub(crate) async fn assert_input_present(&self, field: &str) -> Result<()> {
        self.assert_present(&Self::input_selector(field), true)
            .await
    }

    pub(crate) async fn assert_input_missing(&self, field: &str) -> Result<()> {
        self.assert_missing(&Self::input_selector(field)).await
    }

    /// Whether the first element of `selectors` is checked or selected.
    async fn selected_state(&self, selectors: &[String], what: &str) -> Result<(bool, bool)> {
        #[derive(Deserialize)]
        struct State {
            selected: bool,
            indeterminate: bool,
        }

        let state: State = self
            .with_element(
                selectors,
                "return { selected: dusk.selected(element), indeterminate: Boolean(element.indeterminate) };",
                json!({}),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate {what}.")))?;
        Ok((state.selected, state.indeterminate))
    }

    pub(crate) async fn assert_checked(
        &self,
        field: &str,
        value: Option<&str>,
        checked: bool,
    ) -> Result<()> {
        let (selected, _) = self
            .selected_state(&run::checkbox(field, value), &format!("checkbox [{field}]"))
            .await?;
        if checked {
            check(selected, || {
                format!("Expected checkbox [{field}] to be checked, but it wasn't.")
            })
        } else {
            check(!selected, || {
                format!("Checkbox [{field}] was unexpectedly checked.")
            })
        }
    }

    pub(crate) async fn assert_indeterminate(
        &self,
        field: &str,
        value: Option<&str>,
    ) -> Result<()> {
        let (selected, indeterminate) = self
            .selected_state(&run::checkbox(field, value), &format!("checkbox [{field}]"))
            .await?;
        check(!selected, || {
            format!("Checkbox [{field}] was unexpectedly checked.")
        })?;
        check(indeterminate, || {
            format!("Checkbox [{field}] was not in indeterminate state.")
        })
    }

    pub(crate) async fn assert_radio_selected(
        &self,
        field: &str,
        value: &str,
        selected: bool,
    ) -> Result<()> {
        let (state, _) = self
            .selected_state(
                &run::radio(field, value),
                &format!("radio button [{field}] with the value [{value}]"),
            )
            .await?;
        if selected {
            check(state, || {
                format!("Expected radio [{field}] to be selected, but it wasn't.")
            })
        } else {
            check(!state, || {
                format!("Radio [{field}] was unexpectedly selected.")
            })
        }
    }

    /// The options of the select `field`: each one's value, and whether it is selected.
    async fn options(&self, field: &str) -> Result<Vec<(String, bool)>> {
        self.with_element(
            &run::selection(field),
            "return Array.from(element.querySelectorAll('option')).map((option) => [option.value, option.selected]);",
            json!({}),
        )
        .await?
        .ok_or_else(|| Error::failed(format!("Unable to locate select field [{field}].")))
    }

    /// Whether `value` is selected in the select `field`.
    pub(crate) async fn is_selected(&self, field: &str, value: &str) -> Result<bool> {
        Ok(self
            .options(field)
            .await?
            .iter()
            .any(|(option, selected)| option == value && *selected))
    }

    pub(crate) async fn assert_selected(
        &self,
        field: &str,
        value: &str,
        selected: bool,
    ) -> Result<()> {
        let state = self.is_selected(field, value).await?;
        if selected {
            check(state, || {
                format!("Expected value [{value}] to be selected for [{field}], but it wasn't.")
            })
        } else {
            check(!state, || {
                format!("Unexpected value [{value}] selected for [{field}].")
            })
        }
    }

    pub(crate) async fn assert_select_options(
        &self,
        field: &str,
        values: &[String],
        has: bool,
    ) -> Result<()> {
        let options = self.options(field).await?;
        let available: Vec<&String> = values
            .iter()
            .filter(|value| options.iter().any(|(option, _)| option == *value))
            .collect();
        if has {
            check(available.len() == values.len(), || {
                format!(
                    "Expected options [{}] for selection field [{field}] to be available.",
                    values.join(",")
                )
            })
        } else {
            check(available.is_empty(), || {
                format!(
                    "Unexpected options [{}] for selection field [{field}].",
                    values.join(",")
                )
            })
        }
    }

    pub(crate) async fn assert_value(
        &self,
        selector: &str,
        value: &str,
        equal: bool,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct Found {
            tag: String,
            value: Option<String>,
        }

        let found: Found = self
            .with_element(
                &[selector.to_owned()],
                "return { tag: element.tagName.toLowerCase(), value: dusk.attribute(element, 'value') };",
                json!({}),
            )
            .await?
            .ok_or_else(|| self.missing(selector))?;
        let css = self.css(selector);
        check(VALUE_TAGS.contains(&found.tag.as_str()), || {
            format!("This assertion cannot be used with the element [{css}].")
        })?;
        let actual = found.value.unwrap_or_default();
        if equal {
            check(actual == value, || {
                format!("Did not see expected value [{value}] within element [{css}].")
            })
        } else {
            check(actual != value, || {
                format!("Saw unexpected value [{value}] within element [{css}].")
            })
        }
    }

    /// The attribute `attribute` of the element `selector` matches, as WebDriver reads it.
    pub(crate) async fn attribute(
        &self,
        selector: &str,
        attribute: &str,
    ) -> Result<Option<String>> {
        self.with_element(
            &[selector.to_owned()],
            "return dusk.attribute(element, args.attribute);",
            json!({ "attribute": attribute }),
        )
        .await?
        .ok_or_else(|| self.missing(selector))
    }

    pub(crate) async fn assert_attribute(
        &self,
        selector: &str,
        attribute: &str,
        value: &str,
    ) -> Result<()> {
        let actual = self.attribute(selector, attribute).await?;
        let Some(actual) = actual else {
            return Err(Error::Failed(format!(
                "Did not see expected attribute [{attribute}] within element [{}].",
                self.css(selector)
            )));
        };
        check(actual == value, || {
            format!(
                "Expected '{attribute}' attribute [{value}] does not equal actual value [{actual}]."
            )
        })
    }

    pub(crate) async fn assert_attribute_missing(
        &self,
        selector: &str,
        attribute: &str,
    ) -> Result<()> {
        let actual = self.attribute(selector, attribute).await?;
        check(actual.is_none(), || {
            format!(
                "Saw unexpected attribute [{attribute}] within element [{}].",
                self.css(selector)
            )
        })
    }

    pub(crate) async fn assert_attribute_contains(
        &self,
        selector: &str,
        attribute: &str,
        value: &str,
        contains: bool,
    ) -> Result<()> {
        let actual = self.attribute(selector, attribute).await?;
        if contains {
            let Some(actual) = actual else {
                return Err(Error::Failed(format!(
                    "Did not see expected attribute [{attribute}] within element [{}].",
                    self.css(selector)
                )));
            };
            check(actual.contains(value), || {
                format!(
                    "Attribute '{attribute}' does not contain [{value}]. Full attribute value was [{actual}]."
                )
            })
        } else {
            let Some(actual) = actual else { return Ok(()) };
            check(!actual.contains(value), || {
                format!(
                    "Attribute '{attribute}' contains [{value}]. Full attribute value was [{actual}]."
                )
            })
        }
    }

    pub(crate) async fn assert_visible(&self, selector: &str) -> Result<()> {
        let displayed = self
            .displayed(selector)
            .await?
            .ok_or_else(|| self.missing(selector))?;
        check(displayed, || {
            format!("Element [{}] is not visible.", self.css(selector))
        })
    }

    pub(crate) async fn assert_present(&self, selector: &str, present: bool) -> Result<()> {
        let found = self.displayed(selector).await?.is_some();
        if present {
            check(found, || {
                format!("Element [{}] is not present.", self.css(selector))
            })
        } else {
            check(!found, || {
                format!("Element [{}] is present.", self.css(selector))
            })
        }
    }

    pub(crate) async fn assert_missing(&self, selector: &str) -> Result<()> {
        let displayed = self.displayed(selector).await?;
        check(displayed != Some(true), || {
            format!("Saw unexpected element [{}].", self.css(selector))
        })
    }

    pub(crate) fn assert_dialog_opened(&self, message: &str) -> Result<()> {
        let dialog = self.window.dialog().ok_or_else(|| {
            Error::failed(format!(
                "Expected a dialog with the message [{message}], but no dialog is open."
            ))
        })?;
        check(dialog.message == message, || {
            format!(
                "Expected dialog message [{message}] does not equal actual message [{}].",
                dialog.message
            )
        })
    }

    pub(crate) async fn assert_enabled(&self, field: &str, enabled: bool) -> Result<()> {
        let state: bool = self
            .with_element(
                &run::field(field),
                "return dusk.enabled(element);",
                json!({}),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate field [{field}].")))?;
        check(state == enabled, || {
            format!(
                "Expected element [{field}] to be {}, but it wasn't.",
                if enabled { "enabled" } else { "disabled" }
            )
        })
    }

    pub(crate) async fn assert_button_enabled(&self, button: &str, enabled: bool) -> Result<()> {
        let state = self
            .button_enabled(button)
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate button [{button}].")))?;
        check(state == enabled, || {
            format!(
                "Expected button [{button}] to be {}, but it wasn't.",
                if enabled { "enabled" } else { "disabled" }
            )
        })
    }

    pub(crate) async fn assert_focused(&self, field: &str, focused: bool) -> Result<()> {
        let state: bool = self
            .with_element(
                &run::field(field),
                "return document.activeElement === element;",
                json!({}),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate field [{field}].")))?;
        if focused {
            check(state, || {
                format!("Expected element [{field}] to be focused, but it wasn't.")
            })
        } else {
            check(!state, || {
                format!("Expected element [{field}] not to be focused, but it was.")
            })
        }
    }

    /// The address of the page in the window.
    pub(crate) async fn current_url(&self) -> Result<Url> {
        let url = self.top_url().await?;
        Url::parse(&url).map_err(|_| {
            Error::failed(format!(
                "The browser isn't on a page with an address: [{url}]."
            ))
        })
    }

    pub(crate) async fn assert_url_is(&self, expected: &str) -> Result<()> {
        let url = self.current_url().await?;
        let actual = url_without_query(&url);
        check(
            glob(expected, &actual) || glob(expected, actual.trim_end_matches('/')),
            || format!("Actual URL [{url}] does not equal expected URL [{expected}]."),
        )
    }

    pub(crate) async fn assert_url_part(
        &self,
        part: &str,
        expected: &str,
        equal: bool,
    ) -> Result<()> {
        let url = self.current_url().await?;
        let actual = match part {
            "scheme" => url.scheme().to_owned(),
            "host" => url.host_str().unwrap_or_default().to_owned(),
            _ => url
                .port_or_known_default()
                .map(|port| port.to_string())
                .unwrap_or_default(),
        };
        if equal {
            check(glob(expected, &actual), || {
                format!("Actual {part} [{actual}] does not equal expected {part} [{expected}].")
            })
        } else {
            check(actual != expected, || {
                format!(
                    "{} [{expected}] should not equal the actual value.",
                    capitalize(part)
                )
            })
        }
    }

    pub(crate) async fn assert_path(&self, kind: &str, path: &str) -> Result<()> {
        let url = self.current_url().await?;
        let actual = url.path();
        match kind {
            "is" => check(glob(path, actual), || {
                format!("Actual path [{actual}] does not equal expected path [{path}].")
            }),
            "is_not" => check(actual != path, || {
                format!("Path [{path}] should not equal the actual value.")
            }),
            "begins" => check(actual.starts_with(path), || {
                format!("Actual path [{actual}] does not begin with expected path [{path}].")
            }),
            "ends" => check(actual.ends_with(path), || {
                format!("Actual path [{actual}] does not end with expected path [{path}].")
            }),
            _ => check(actual.contains(path), || {
                format!("Actual path [{actual}] does not contain the expected string [{path}].")
            }),
        }
    }

    pub(crate) async fn assert_query_string(
        &self,
        name: &str,
        value: Option<&str>,
        has: bool,
    ) -> Result<()> {
        let url = self.current_url().await?;
        let array = format!("{name}[]");
        let values: Vec<String> = url
            .query_pairs()
            .filter(|(key, _)| key == name || *key == array)
            .map(|(_, value)| value.into_owned())
            .collect();

        if !has {
            return check(values.is_empty(), || {
                format!("Found unexpected query string parameter [{name}] in [{url}].")
            });
        }
        check(!values.is_empty(), || {
            format!("Did not see expected query string parameter [{name}] in [{url}].")
        })?;
        let Some(value) = value else { return Ok(()) };
        let actual = values.join(",");
        check(actual == value, || {
            format!("Query string parameter [{name}] had value [{actual}], but expected [{value}].")
        })
    }

    pub(crate) async fn assert_fragment(&self, kind: &str, fragment: &str) -> Result<()> {
        let url = self.current_url().await?;
        let actual = url.fragment().unwrap_or_default();
        match kind {
            "is" => check(glob(fragment, actual), || {
                format!("Actual fragment [{actual}] does not equal expected fragment [{fragment}].")
            }),
            "begins" => check(actual.starts_with(fragment), || {
                format!(
                    "Actual fragment [{actual}] does not begin with expected fragment [{fragment}]."
                )
            }),
            _ => check(actual != fragment, || {
                format!("Fragment [{fragment}] should not equal the actual value.")
            }),
        }
    }

    pub(crate) async fn assert_cookie(
        &self,
        name: &str,
        decrypt: bool,
        value: Option<&str>,
        has: bool,
    ) -> Result<()> {
        let actual = self.cookie(name, decrypt).await?;
        if !has {
            return check(actual.is_none(), || {
                format!("Found unexpected cookie [{name}].")
            });
        }
        let Some(actual) = actual else {
            return Err(Error::Failed(format!(
                "Did not find expected cookie [{name}]."
            )));
        };
        let Some(value) = value else { return Ok(()) };
        check(actual == value, || {
            format!("Cookie [{name}] had value [{actual}], but expected [{value}].")
        })
    }

    pub(crate) fn assert_no_console_errors(&self) -> Result<()> {
        let errors: Vec<String> = self
            .window
            .console()
            .into_iter()
            .filter(crate::ConsoleMessage::is_error)
            .map(|message| format!("  {}", message.message))
            .collect();
        check(errors.is_empty(), || {
            format!("The browser's console has errors:\n{}", errors.join("\n"))
        })
    }

    pub(crate) fn assert_console_logged(&self, text: &str) -> Result<()> {
        let logged = self
            .window
            .console()
            .iter()
            .any(|message| message.message.contains(text));
        check(logged, || {
            format!("Did not see expected console message [{text}].")
        })
    }
}

fn capitalize(text: &str) -> String {
    let mut characters = text.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_compared_without_their_query_string() {
        let url = |text: &str| Url::parse(text).unwrap();

        assert_eq!(
            url_without_query(&url("http://localhost:8000/users/1?tab=2#top")),
            "http://localhost:8000/users/1"
        );
        assert_eq!(
            url_without_query(&url("https://example.com/")),
            "https://example.com/"
        );
        assert_eq!(url_without_query(&url("about:blank")), "about:blank");
        assert_eq!(url_without_query(&url("about:blank#top")), "about:blank");
        assert_eq!(
            url_without_query(&url("data:text/html,hello")),
            "data:text/html,hello"
        );
    }

    #[test]
    fn globs_match_like_dusks_patterns() {
        assert!(glob("/users/*", "/users/42"));
        assert!(glob("/users/*/edit", "/users/42/edit"));
        assert!(glob("*", ""));
        assert!(glob("http://*/home", "http://localhost:8000/home"));
        assert!(!glob("/users/*/edit", "/users/42"));
        assert!(!glob("/users", "/users/42"));
    }

    #[test]
    fn script_values_compare_like_assert_equals() {
        assert!(loosely_equal(&json!(2), &json!(2.0)));
        assert!(loosely_equal(&json!(2), &json!("2")));
        assert!(loosely_equal(&json!(true), &json!(true)));
        assert!(!loosely_equal(&json!(true), &json!(1)));
        assert!(!loosely_equal(&json!("a"), &json!("b")));
    }
}
