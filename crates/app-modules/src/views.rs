//! The functions modules add to MiniJinja views.

use laravel::container::Registrar;
use laravel::view::minijinja::value::{Kwargs, Value};
use laravel::view::minijinja::{self, Error, ErrorKind};

use crate::lang;
use crate::registry::Registry;

/// Add `__`, `trans`, `trans_choice`, `module_enabled` and `module_asset` to every view.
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

/// `{{ __("blog::messages.welcome", name=user.name) }}`
fn translate(key: String, replace: Kwargs) -> Result<String, Error> {
    let pairs = replacements(&replace)?;
    Ok(lang::trans_with(
        &key,
        pairs
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    ))
}

/// `{{ trans_choice("blog::messages.posts", posts|length) }}`
fn translate_choice(key: String, count: Value, replace: Kwargs) -> Result<String, Error> {
    let count = i64::try_from(count.clone()).map_err(|_| {
        Error::new(
            ErrorKind::InvalidOperation,
            format!("trans_choice needs a whole number as its count, not {count}"),
        )
    })?;
    let pairs = replacements(&replace)?;
    Ok(lang::trans_choice(
        &key,
        count,
        pairs
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    ))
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
