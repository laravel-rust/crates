//! The `svg(...)` function that templates call.

use laravel::view::minijinja::value::{Kwargs, Value, ValueKind};
use laravel::view::minijinja::{Error, ErrorKind};

use crate::Svg;
use crate::svg::is_attribute_name;

/// `svg(name, class, attributes, ...)`: an icon as HTML that a template writes out as it is.
///
/// ```html
/// {{ svg("icon-camera") }}
/// {{ svg("icon-camera", "w-6 h-6") }}
/// {{ svg("icon-camera", "w-6 h-6", {"id": "settings-icon"}) }}
/// {{ svg("icon-camera", class="w-6 h-6", width=20, aria_hidden=true) }}
/// {{ svg("icon-camera", attrs={"x-on:click": "open = true"}) }}
/// ```
pub(crate) fn svg(
    name: &str,
    class: Option<Value>,
    attributes: Option<Value>,
    options: Kwargs,
) -> Result<Value, Error> {
    let mut svg = crate::svg(name).map_err(invalid)?;

    // The second argument is the classes, or the attributes when there are no classes to add.
    for argument in [class, attributes].into_iter().flatten() {
        svg = match argument.kind() {
            ValueKind::Map => apply_attributes(svg, &argument)?,
            _ => apply_class(svg, &argument)?,
        };
    }

    for option in options.args() {
        let value: Value = options.get(option)?;

        svg = match option {
            "class" => apply_class(svg, &value)?,
            "attrs" => apply_attributes(svg, &value)?,
            // A keyword can't hold a dash, so `aria_hidden=true` stands for `aria-hidden`.
            _ => apply_attribute(svg, &option.replace('_', "-"), &value)?,
        };
    }

    options.assert_all_used()?;

    Ok(Value::from_safe_string(svg.to_html()))
}

/// Add classes given as text or as a list of texts. Nothing is added for `none`.
fn apply_class(svg: Svg, class: &Value) -> Result<Svg, Error> {
    match class.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(svg),
        ValueKind::String => Ok(svg.class(class.as_str().unwrap_or_default())),
        ValueKind::Seq | ValueKind::Iterable => {
            let mut svg = svg;

            for part in class.try_iter()? {
                svg = apply_class(svg, &part)?;
            }

            Ok(svg)
        }
        _ => Err(invalid(format!(
            "An icon's class is text or a list of texts, and `{class}` is neither."
        ))),
    }
}

/// Apply a map of attributes, whose names are taken as they are written.
fn apply_attributes(mut svg: Svg, attributes: &Value) -> Result<Svg, Error> {
    match attributes.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(svg),
        ValueKind::Map => {
            for name in attributes.try_iter()? {
                let value = attributes.get_item(&name)?;
                let name = name
                    .as_str()
                    .map_or_else(|| name.to_string(), str::to_owned);

                svg = apply_attribute(svg, &name, &value)?;
            }

            Ok(svg)
        }
        _ => Err(invalid(format!(
            "An icon's attributes are a map of names to values, and `{attributes}` isn't one."
        ))),
    }
}

/// Apply one attribute as templates mean it: text and numbers are values, `true` writes the
/// attribute without a value, and `false` or `none` leaves it out.
fn apply_attribute(svg: Svg, name: &str, value: &Value) -> Result<Svg, Error> {
    if name == "class" {
        return apply_class(svg, value);
    }

    if !is_attribute_name(name) {
        return Err(invalid(crate::Error::InvalidAttribute(name.to_owned())));
    }

    match value.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(svg.without(name)),
        ValueKind::Bool if value.is_true() => Ok(svg.flag(name)),
        ValueKind::Bool => Ok(svg.without(name)),
        ValueKind::String => Ok(svg.attr(name, value.as_str().unwrap_or_default())),
        ValueKind::Number => Ok(svg.attr(name, value)),
        _ => Err(invalid(format!(
            "The `{name}` attribute of an icon is text, a number, `true` or `false`, and `{value}` is none of those."
        ))),
    }
}

fn invalid(reason: impl ToString) -> Error {
    Error::new(ErrorKind::InvalidOperation, reason.to_string())
}
