//! The functions that templates call to draw a chart given to the view as data.

use laravel::view::minijinja::value::{Kwargs, Value, ValueKind};
use laravel::view::minijinja::{Error, ErrorKind};

use crate::spec::Spec;

/// `render_chart(chart, class, attrs, ...)`: the chart's element and script inside a
/// `<div data-charts>`. Every argument after the chart is an attribute of that `<div>`.
///
/// ```html
/// {{ render_chart(chart) }}
/// {{ render_chart(chart, class="rounded border p-4") }}
/// {{ render_chart(chart, class=["card", "card--wide"], aria_label="Sales per month") }}
/// {{ render_chart(chart, attrs={"x-show": "open", "data-turbo-permanent": true}) }}
/// ```
pub(crate) fn render_chart(chart: &Value, options: Kwargs) -> Result<Value, Error> {
    let spec = spec(chart, "render_chart")?;
    let mut attributes: Vec<(String, Option<String>)> = Vec::new();

    for option in options.args() {
        let value: Value = options.get(option)?;

        match option {
            "class" => add_class(&mut attributes, &value)?,
            "attrs" => add_attributes(&mut attributes, &value)?,
            // A keyword can't hold a dash, so `aria_label="..."` stands for `aria-label`.
            _ => add_attribute(&mut attributes, &option.replace('_', "-"), &value)?,
        }
    }

    options.assert_all_used()?;

    spec.render(&attributes)
        .map(Value::from_safe_string)
        .map_err(invalid)
}

/// `chart_container(chart)`: the chart's element alone, for a page that prints its scripts
/// somewhere else.
pub(crate) fn chart_container(chart: &Value) -> Result<Value, Error> {
    spec(chart, "chart_container")?
        .container()
        .map(Value::from_safe_string)
        .map_err(invalid)
}

/// `chart_script(chart)`: the script that draws the chart into its element.
pub(crate) fn chart_script(chart: &Value) -> Result<Value, Error> {
    spec(chart, "chart_script")?
        .script()
        .map(Value::from_safe_string)
        .map_err(invalid)
}

/// Reads the chart back from the data of the view.
fn spec(chart: &Value, function: &str) -> Result<Spec, Error> {
    let not_a_chart = |reason: String| {
        invalid(format!(
            "`{function}(..)` takes a chart that was given to the view as data, as in `data! {{ chart }}`: {reason}"
        ))
    };

    if chart.kind() != ValueKind::Map {
        return Err(not_a_chart(format!("`{chart}` isn't one")));
    }

    let json = serde_json::to_value(chart).map_err(|error| not_a_chart(error.to_string()))?;

    serde_json::from_value(json).map_err(|error| not_a_chart(error.to_string()))
}

/// Adds classes given as text or as a list of texts. Nothing is added for `none`.
fn add_class(attributes: &mut Vec<(String, Option<String>)>, class: &Value) -> Result<(), Error> {
    match class.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(()),
        ValueKind::String => {
            let class = class.as_str().unwrap_or_default().trim();
            if class.is_empty() {
                return Ok(());
            }

            match attributes.iter_mut().find(|(name, _)| name == "class") {
                Some((_, Some(classes))) => {
                    classes.push(' ');
                    classes.push_str(class);
                }
                Some((_, classes)) => *classes = Some(class.to_owned()),
                None => attributes.push(("class".to_owned(), Some(class.to_owned()))),
            }

            Ok(())
        }
        ValueKind::Seq | ValueKind::Iterable => {
            for part in class.try_iter()? {
                add_class(attributes, &part)?;
            }

            Ok(())
        }
        _ => Err(invalid(format!(
            "A chart's class is text or a list of texts, and `{class}` is neither."
        ))),
    }
}

/// Adds a map of attributes, whose names are taken as they are written.
fn add_attributes(
    attributes: &mut Vec<(String, Option<String>)>,
    map: &Value,
) -> Result<(), Error> {
    match map.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(()),
        ValueKind::Map => {
            for name in map.try_iter()? {
                let value = map.get_item(&name)?;
                let name = name
                    .as_str()
                    .map_or_else(|| name.to_string(), str::to_owned);

                add_attribute(attributes, &name, &value)?;
            }

            Ok(())
        }
        _ => Err(invalid(format!(
            "A chart's attributes are a map of names to values, and `{map}` isn't one."
        ))),
    }
}

/// Adds one attribute as templates mean it: text and numbers are values, `true` writes the
/// attribute without a value, and `false` or `none` leaves it out.
fn add_attribute(
    attributes: &mut Vec<(String, Option<String>)>,
    name: &str,
    value: &Value,
) -> Result<(), Error> {
    if name == "class" {
        return add_class(attributes, value);
    }

    if !crate::spec::is_attribute_name(name) {
        return Err(invalid(crate::Error::InvalidAttribute(name.to_owned())));
    }

    let value = match value.kind() {
        ValueKind::None | ValueKind::Undefined => None,
        ValueKind::Bool if value.is_true() => Some(None),
        ValueKind::Bool => None,
        ValueKind::String => Some(Some(value.as_str().unwrap_or_default().to_owned())),
        ValueKind::Number => Some(Some(value.to_string())),
        _ => {
            return Err(invalid(format!(
                "The `{name}` attribute of a chart is text, a number, `true` or `false`, and `{value}` is none of those."
            )));
        }
    };

    attributes.retain(|(existing, _)| existing != name);
    if let Some(value) = value {
        attributes.push((name.to_owned(), value));
    }

    Ok(())
}

fn invalid(reason: impl ToString) -> Error {
    Error::new(ErrorKind::InvalidOperation, reason.to_string())
}
