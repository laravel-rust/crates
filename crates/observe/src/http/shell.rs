//! The dashboard's page and its files.

use laravel::container::Inject;
use laravel::embed::Embedded;
use laravel::http::{IntoResponse, Request, Response};
use laravel::routing::Params;
use laravel::view::Html;
use serde_json::json;

use super::gate;
use crate::store::Observe;

/// A stamp of the dashboard's files, made when the crate is built. It is part of their
/// address, so a browser can keep them until the files change.
pub(crate) const STAMP: &str = env!("OBSERVE_ASSETS");

/// What the dashboard's page may load and do: its own scripts, styles, fonts and data, and
/// nothing else. The page shows text that comes from the application (routes, statements,
/// log lines, error messages); should any of it ever be read as markup, it still could not
/// run a script or send anything anywhere.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// The headers every page of the dashboard is sent with.
pub(crate) fn page_headers(policy: &'static str) -> [(&'static str, &'static str); 5] {
    [
        ("Cache-Control", "no-store"),
        ("Content-Security-Policy", policy),
        ("X-Frame-Options", "DENY"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "same-origin"),
    ]
}

/// Whether a path names one of the dashboard's files and nothing outside them.
fn is_plain(file: &str) -> bool {
    !file.is_empty()
        && !file.starts_with('/')
        && file
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && file.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '/' | '.' | '-' | '_')
        })
        && matches!(
            file.rsplit('.').next(),
            Some("js" | "css" | "svg" | "woff2" | "txt")
        )
}

fn files() -> Embedded {
    laravel::embed!("resources/dashboard")
}

fn content_type(file: &str) -> &'static str {
    match file.rsplit('.').next() {
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("html") => "text/html; charset=utf-8",
        Some("json") => "application/json",
        _ => "text/plain; charset=utf-8",
    }
}

/// `GET {path}/assets/{version}/{*file}`: one of the dashboard's files.
pub async fn asset(Params((version, file)): Params<(String, String)>) -> Response {
    // In a debug build the files come from the disk, so a path is only followed when it
    // can't lead out of the dashboard's folder.
    let Some(contents) = is_plain(&file).then(|| files().get(&file)).flatten() else {
        return Response::new("Not found").with_status(404);
    };

    // In a debug build the files are read from disk as they are edited.
    let cache = if version == STAMP && !cfg!(debug_assertions) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    Response::new(contents.to_vec()).with_headers([
        ("Content-Type", content_type(&file)),
        ("Cache-Control", cache),
        ("X-Content-Type-Options", "nosniff"),
    ])
}

/// `GET {path}` and every page under it: the dashboard.
///
/// # Errors
///
/// Fails when the session can't provide a token for the page.
pub async fn page(observe: Inject<Observe>, request: Request) -> laravel::Result<Response> {
    let csrf = laravel::session::csrf_token()?;

    if !gate::admits(&observe, request).await? {
        return Ok(gate::closed(&observe));
    }

    let config = laravel::config();
    let base = observe.config.base();
    let settings = json!({
        "base": base,
        // The application's own name. A dashboard that records nothing has no data under
        // it, and shows the services it finds instead.
        "app": observe.application(),
        "mode": observe.config.mode.as_str(),
        "others": observe.config.shows_others(),
        "env": config.app.env.as_str(),
        "version": env!("CARGO_PKG_VERSION"),
        "release": observe.config.release,
        "csrf": csrf,
        "token": observe.config.token.is_some(),
    });

    let template = files()
        .get("index.html")
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    let html = template
        .replace("__ASSETS__", &format!("{base}/assets/{STAMP}"))
        // Inside a script element only `<` could end the data early.
        .replace("__CONFIG__", &settings.to_string().replace('<', "\\u003c"));

    Ok(Html::raw(html).with_headers(page_headers(PAGE_POLICY)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dashboard_files_are_embedded() {
        let files = files();

        for file in [
            "index.html",
            "css/observe.css",
            "js/main.js",
            "js/theme.js",
            "favicon.svg",
            "fonts/instrument-sans-latin.woff2",
        ] {
            assert!(
                files.get(file).is_some_and(|contents| !contents.is_empty()),
                "{file} is missing"
            );
        }

        let page = String::from_utf8_lossy(files.get("index.html").unwrap_or_default());
        assert!(page.contains("__ASSETS__/js/main.js") && page.contains("__CONFIG__"));
        assert_eq!(STAMP.len(), 16);
    }

    #[test]
    fn only_the_dashboards_own_files_can_be_asked_for() {
        for file in [
            "js/main.js",
            "js/pages/slow-queries.js",
            "css/observe.css",
            "favicon.svg",
            "fonts/instrument-sans-latin.woff2",
            "fonts/OFL-FragmentMono.txt",
        ] {
            assert!(is_plain(file), "{file}");
        }

        for file in [
            "",
            "index.html",
            "../Cargo.toml",
            "js/../../Cargo.toml",
            "js/..%2f..%2fCargo.toml",
            "/etc/passwd",
            "js//main.js",
            "js/./main.js",
            "js\\main.js",
            "js/main.js\0.css",
            ".env",
            "js/main.rs",
            "fonts/",
        ] {
            assert!(!is_plain(file), "{file:?}");
        }
    }

    #[test]
    fn files_are_sent_as_what_they_are() {
        assert_eq!(content_type("js/main.js"), "text/javascript; charset=utf-8");
        assert_eq!(content_type("css/observe.css"), "text/css; charset=utf-8");
        assert_eq!(
            content_type("fonts/instrument-sans-latin.woff2"),
            "font/woff2"
        );
        assert_eq!(content_type("favicon.svg"), "image/svg+xml");
        assert_eq!(
            content_type("fonts/OFL-FragmentMono.txt"),
            "text/plain; charset=utf-8"
        );
    }
}
