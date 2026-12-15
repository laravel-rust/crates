//! The dashboard: its page, its files, who may open it, and the JSON it reads.

use laravel::container::Registrar;
use laravel::http::middleware::Throttle;

use crate::ObserveConfig;

pub(crate) mod api;
pub(crate) mod findings;
pub(crate) mod gate;
pub(crate) mod search;
pub(crate) mod shell;

/// Add the dashboard's routes under the configured path.
pub(crate) fn register(app: &mut Registrar, config: &ObserveConfig) {
    let base = config.base().to_owned();
    let files = format!("{base}/assets/{{version}}/{{*file}}");

    // The dashboard's files are the same for everyone and need no session.
    app.routing().routes(move |route| {
        route.get(&files, shell::asset);
    });

    app.routing().web(move |route| {
        let at = |path: &str| format!("{base}{path}");

        route.get(&at("/login"), gate::form);
        route
            .post(&at("/login"), gate::sign_in)
            .middleware(Throttle::per_minute(10));
        route.post(&at("/logout"), gate::sign_out);

        route.get(&at("/api/meta"), api::meta);
        route.get(&at("/api/tape"), api::tape);
        route.get(&at("/api/overview"), api::overview);
        route.get(&at("/api/operations"), api::operations);
        route.get(&at("/api/operations/{operation}"), api::operation);
        route.get(&at("/api/entries"), api::entries);
        route.get(&at("/api/entries/{entry}"), api::entry);
        route.get(&at("/api/entries/{entry}/spans"), search::spans);
        route.get(&at("/api/fields"), search::fields);
        route.get(&at("/api/errors"), api::errors);
        route.get(&at("/api/errors/{error}"), api::error);
        route.post(&at("/api/errors/{error}"), api::update_error);
        route.get(&at("/api/logs"), api::logs);
        route.get(&at("/api/findings"), findings::findings);
        route.get(&at("/api/slow-queries"), findings::slow_queries);
        route.get(&at("/api/functions"), findings::functions);

        // Every other address under the path is a page of the dashboard, which finds its
        // own way from the address once it has loaded.
        route.get(&base, shell::page);
        route.get(&at("/{*page}"), shell::page);
    });
}
