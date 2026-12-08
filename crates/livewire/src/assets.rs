//! livewire.js and the tags that load it, and the template functions.

use laravel::view::minijinja::value::Kwargs;
use laravel::view::minijinja::{Environment, Error, ErrorKind, Value};
use serde_json::Map;

use crate::config::LivewireConfig;
use crate::frame::Scope;

/// The Livewire release whose livewire.js the crate ships in `dist/`.
pub const LIVEWIRE_JS_VERSION: &str = "3.8.13";

/// The namespace the assets are served under: `/vendor/livewire/livewire.min.js`.
pub(crate) const NAMESPACE: &str = "livewire";

/// The `<style>` element Livewire needs: it hides `wire:loading`, `wire:offline`, `wire:dirty`
/// and `wire:cloak` elements until livewire.js shows them, and colours the navigation bar.
#[must_use]
pub fn styles() -> String {
    let config = LivewireConfig::current();
    if let Some(scope) = Scope::current() {
        scope.mark_styles();
    }
    let nonce = laravel::view::csp_nonce()
        .map(|nonce| {
            format!(
                " nonce=\"{}\" data-livewire-style",
                crate::html::escape(&nonce)
            )
        })
        .unwrap_or_default();
    let color = sanitize_color(&config.navigate_progress_bar_color);
    format!(
        "<style{nonce}>[wire\\:loading][wire\\:loading], [wire\\:loading\\.delay][wire\\:loading\\.delay], \
         [wire\\:loading\\.inline-block][wire\\:loading\\.inline-block], [wire\\:loading\\.inline][wire\\:loading\\.inline], \
         [wire\\:loading\\.block][wire\\:loading\\.block], [wire\\:loading\\.flex][wire\\:loading\\.flex], \
         [wire\\:loading\\.table][wire\\:loading\\.table], [wire\\:loading\\.grid][wire\\:loading\\.grid], \
         [wire\\:loading\\.inline-flex][wire\\:loading\\.inline-flex] {{display: none;}}\
         [wire\\:loading\\.delay\\.none][wire\\:loading\\.delay\\.none], [wire\\:loading\\.delay\\.shortest][wire\\:loading\\.delay\\.shortest], \
         [wire\\:loading\\.delay\\.shorter][wire\\:loading\\.delay\\.shorter], [wire\\:loading\\.delay\\.short][wire\\:loading\\.delay\\.short], \
         [wire\\:loading\\.delay\\.default][wire\\:loading\\.delay\\.default], [wire\\:loading\\.delay\\.long][wire\\:loading\\.delay\\.long], \
         [wire\\:loading\\.delay\\.longer][wire\\:loading\\.delay\\.longer], [wire\\:loading\\.delay\\.longest][wire\\:loading\\.delay\\.longest] {{display: none;}}\
         [wire\\:offline][wire\\:offline] {{display: none;}}\
         [wire\\:dirty]:not(textarea):not(input):not(select) {{display: none;}}\
         :root {{--livewire-progress-bar-color: {color};}}\
         [x-cloak=\"x-cloak\"], [x-cloak=\"\"] {{display: none !important;}}\
         [wire\\:cloak=\"wire:cloak\"], [wire\\:cloak=\"\"] {{display: none !important;}}\
         dialog#livewire-error::backdrop {{background-color: rgba(0, 0, 0, .6);}}</style>"
    )
}

/// Keeps a configured colour from closing the style element.
fn sanitize_color(color: &str) -> String {
    color
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || "#(),.% -".contains(*character))
        .collect()
}

/// The `<script>` element that loads livewire.js, with the CSRF token and the update URI it
/// sends requests with. The full build loads in debug mode, the minified one otherwise.
#[must_use]
pub fn scripts() -> String {
    let config = LivewireConfig::current();
    if let Some(scope) = Scope::current() {
        scope.mark_scripts();
    }
    let file = if laravel::config().app.debug {
        "livewire.js"
    } else {
        "livewire.min.js"
    };
    let src = laravel::url::vendor_asset(NAMESPACE, file);
    let token = laravel::session::csrf_token().unwrap_or_default();
    let nonce = laravel::view::csp_nonce()
        .map(|nonce| format!(" nonce=\"{}\"", crate::html::escape(&nonce)))
        .unwrap_or_default();
    let progress = if config.navigate_progress_bar {
        ""
    } else {
        " data-no-progress-bar"
    };
    format!(
        "<script src=\"{}\"{nonce}{progress} data-csrf=\"{}\" data-update-uri=\"{}\" data-navigate-once=\"true\"></script>",
        crate::html::escape(&src),
        crate::html::escape(&token),
        crate::html::escape(&config.update_uri),
    )
}

/// Adds `livewire(..)`, `livewire_styles()` and `livewire_scripts()` to the templates.
pub(crate) fn register(environment: &mut Environment<'static>) {
    environment.add_function("livewire", livewire);
    environment.add_function("livewire_links", crate::pagination::links);
    environment.add_function("livewire_styles", || Value::from_safe_string(styles()));
    environment.add_function("livewire_scripts", || Value::from_safe_string(scripts()));
}

/// `{{ livewire("posts.create-post", key=post.id, post=post.id) }}`: mounts a component where
/// the call is. Keyword arguments other than `key` are the component's parameters; a map as the
/// second argument works too.
#[expect(
    clippy::needless_pass_by_value,
    reason = "MiniJinja passes keyword arguments by value"
)]
fn livewire(name: &str, params: Option<Value>, options: Kwargs) -> Result<Value, Error> {
    let scope = Scope::current().ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidOperation,
            "`livewire()` mounts components in routes of the `web` group, where Livewire's middleware runs",
        )
    })?;
    let mut props = Map::new();
    if let Some(params) = params.filter(|params| !params.is_none() && !params.is_undefined()) {
        match serde_json::to_value(&params) {
            Ok(serde_json::Value::Object(params)) => props.extend(params),
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidOperation,
                    "`livewire()` takes the component's parameters as a map or as keyword arguments",
                ));
            }
        }
    }
    let mut key = None;
    for argument in options.args() {
        let value: Value = options.get(argument)?;
        if argument == "key" {
            if !value.is_none() && !value.is_undefined() {
                key = Some(
                    value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned),
                );
            }
            continue;
        }
        let value = serde_json::to_value(&value).map_err(|error| {
            Error::new(
                ErrorKind::InvalidOperation,
                format!("`{argument}` can't be passed: {error}"),
            )
        })?;
        props.insert(argument.to_owned(), value);
    }
    options.assert_all_used()?;
    Ok(Value::from_safe_string(scope.add_child(
        name.to_owned(),
        key,
        props,
    )))
}
