//! The functions modules add to MiniJinja views.

use laravel::container::Registrar;
use laravel::view::minijinja::value::{Kwargs, Value};
use laravel::view::minijinja::{self, Error, ErrorKind};

use crate::lang;
use crate::registry::Registry;

/// Add `__`, `trans`, `trans_choice`, `module_enabled` and `module_asset` to every view.
///
/// Laravel has a `__` and a `trans_choice` of its own, which these replace. They do what
/// Laravel's do with a text or a count that isn't a module's, so a view written for Laravel's
/// renders the same with the crate installed.
pub(crate) fn register(app: &mut Registrar, registry: &Registry) {
    let running: Vec<(String, Option<String>, String)> = registry
        .all()
        .iter()
        .filter(|info| info.is_enabled())
        .map(|info| {
            (
                info.name().to_owned(),
                info.crate_name().map(ToOwned::to_owned),
                info.alias().to_owned(),
            )
        })
        .collect();
    let aliases = registry.clone();

    app.views().minijinja(move |environment| {
        environment.add_function("__", translate);
        environment.add_function("trans", translate);
        environment.add_function("trans_choice", translate_choice);

        let running = running.clone();
        environment.add_function("module_enabled", move |name: String| {
            running.iter().any(|(module, crate_name, _)| {
                crate::names::matches(&name, module, crate_name.as_deref())
            })
        });

        let aliases = aliases.clone();
        environment.add_function("module_asset", move |name: String, path: String| {
            let alias = aliases
                .find(&name)
                .map_or_else(|| name.to_lowercase(), |info| info.alias().to_owned());
            laravel::url::vendor_asset(&alias, &path)
        });
    });
}

/// `{{ __("blog::messages.welcome", name=user.name) }}`, and Laravel's own
/// `{{ __("Welcome back, :name!", name=user.name) }}`, which [`lang::trans_with`] passes on.
fn translate(key: String, replace: Kwargs) -> Result<String, Error> {
    let pairs = replacements(&replace)?;
    Ok(lang::trans_with(
        &key,
        pairs
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    ))
}

/// `{{ trans_choice("blog::messages.posts", posts|length) }}`, and Laravel's own
/// `{{ trans_choice(count, ":count comment", ":count comments") }}`, which starts with the count.
fn translate_choice(
    first: Value,
    second: Value,
    third: Option<Value>,
    replace: Kwargs,
) -> Result<String, Error> {
    let pairs = replacements(&replace)?;
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let wrong = |message: String| Error::new(ErrorKind::InvalidOperation, message);

    if first.is_number() {
        let (Some(singular), Some(plural)) =
            (second.as_str(), third.as_ref().and_then(Value::as_str))
        else {
            return Err(wrong(
                "trans_choice with a count first needs the singular and the plural text after it"
                    .to_owned(),
            ));
        };

        return Ok(lang::laravel_choice(&first, singular, plural, &pairs));
    }

    let Some(key) = first.as_str() else {
        return Err(wrong(format!(
            "trans_choice needs a key or a count first, not {}",
            first.kind()
        )));
    };
    if third.is_some() {
        return Err(wrong(format!(
            "trans_choice with the key `{key}` takes a count and nothing after it"
        )));
    }
    let count = i64::try_from(second.clone()).map_err(|_| {
        wrong(format!(
            "trans_choice needs a whole number as its count, not {second}"
        ))
    })?;

    Ok(lang::trans_choice(key, count, pairs))
}

/// The keyword arguments as placeholder names and their text.
fn replacements(kwargs: &Kwargs) -> Result<Vec<(String, String)>, Error> {
    let names: Vec<String> = kwargs.args().map(ToOwned::to_owned).collect();
    names
        .into_iter()
        .map(|name| {
            let value: Value = kwargs.get(&name)?;
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), ToOwned::to_owned);
            Ok((name, text))
        })
        .collect::<Result<_, minijinja::Error>>()
}
