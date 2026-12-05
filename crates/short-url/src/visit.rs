use laravel::event::Event;
use laravel::http::{Redirect, Request};
use laravel::model::create;
use laravel::routing::Params;

use crate::{ShortUrl, ShortUrlVisit, agent};

/// Dispatched after a short URL was visited and the visit was stored, before the visitor
/// is redirected.
#[derive(Debug, Clone, Event)]
pub struct ShortUrlVisited {
    /// The short URL that was visited.
    pub short_url: ShortUrl,
    /// The visit that was stored.
    pub visit: ShortUrlVisit,
}

/// The handler of the default route, `GET {prefix}/{key}`: records the visit and redirects
/// to the destination, or answers `404` when the short URL doesn't exist or isn't usable.
///
/// Register it on a route of your own when the default route doesn't suit you:
///
/// ```ignore
/// route.get("/s/{key}", laravel_short_url::redirect);
/// ```
///
/// # Errors
///
/// Fails with a `404` for an unknown, inactive or used-up short URL, and with the database's
/// error when the visit can't be stored.
pub async fn redirect(Params(key): Params<String>, request: Request) -> laravel::Result<Redirect> {
    let Some(short_url) = ShortUrl::find_by_key(&key).await? else {
        laravel::abort!(404);
    };

    short_url.visit(&request).await
}

impl ShortUrl {
    /// Handle a visit: check that the short URL may be used, store the visit, dispatch
    /// [`ShortUrlVisited`], and return the redirect to the destination.
    ///
    /// # Errors
    ///
    /// Fails with a `404` when the short URL isn't active or was single-use and has been
    /// visited, and with the database's error when the visit can't be stored.
    pub async fn visit(&self, request: &Request) -> laravel::Result<Redirect> {
        let visit = self.record_visit(request).await?;

        let event = ShortUrlVisited {
            short_url: self.clone(),
            visit,
        };

        // The visitor is on their way. A listener that fails shouldn't stop them.
        if let Err(error) = event.dispatch().await {
            laravel::report(error);
        }

        let query = self
            .forward_query_params
            .then(|| request.full_url())
            .and_then(|url| url.split_once('?').map(|(_, query)| query.to_owned()));

        let status = u16::try_from(self.redirect_status_code).unwrap_or(302);

        Ok(Redirect::to(self.destination_with_query(query.as_deref())).status(status))
    }

    /// Check that the short URL may be used, and store the visit. What is stored about the
    /// visitor follows the short URL's tracking options.
    ///
    /// # Errors
    ///
    /// Fails with a `404` when the short URL isn't active or was single-use and has been
    /// visited, and with the database's error when the visit can't be stored.
    pub async fn record_visit(&self, request: &Request) -> laravel::Result<ShortUrlVisit> {
        if !self.is_active() {
            laravel::abort!(404);
        }
        if self.single_use && self.visits().count().await? > 0 {
            laravel::abort!(404);
        }

        let user_agent = if self.track_visits {
            agent::parse(request.header("user-agent"))
        } else {
            agent::Agent::default()
        };
        let tracked = |wanted: bool| self.track_visits && wanted;

        let visit = create!(ShortUrlVisit {
            short_url_id: self.id,
            visited_at: laravel::now(),
            ip_address: tracked(self.track_ip_address).then(|| request.ip().to_string()),
            operating_system: user_agent
                .operating_system
                .filter(|_| self.track_operating_system),
            operating_system_version: user_agent
                .operating_system_version
                .filter(|_| self.track_operating_system_version),
            browser: user_agent.browser.filter(|_| self.track_browser),
            browser_version: user_agent
                .browser_version
                .filter(|_| self.track_browser_version),
            referer_url: tracked(self.track_referer_url)
                .then(|| request.header("referer").map(str::to_owned))
                .flatten(),
            device_type: user_agent
                .device_type
                .filter(|_| self.track_device_type)
                .map(|device| device.as_str().to_owned()),
        })
        .await?;

        // Two visitors can arrive at a single-use short URL in the same instant and both find
        // it unvisited. Only the one whose visit was stored first may go on.
        if self.single_use {
            let first = self.visits().order_by(ShortUrlVisit::id).first().await?;

            if first.is_some_and(|first| first.id != visit.id) {
                visit.delete().await?;
                laravel::abort!(404);
            }
        }

        Ok(visit)
    }

    /// The destination with a visit's query string added, as it is when query parameters are
    /// forwarded. The destination's own query and fragment are kept.
    #[must_use]
    pub fn destination_with_query(&self, query: Option<&str>) -> String {
        let Some(query) = query.filter(|query| !query.is_empty()) else {
            return self.destination_url.clone();
        };

        let (address, fragment) = match self.destination_url.split_once('#') {
            Some((address, fragment)) => (address, Some(fragment)),
            None => (self.destination_url.as_str(), None),
        };

        let separator = if !address.contains('?') {
            "?"
        } else if address.ends_with(['?', '&']) {
            ""
        } else {
            "&"
        };

        match fragment {
            Some(fragment) => format!("{address}{separator}{query}#{fragment}"),
            None => format!("{address}{separator}{query}"),
        }
    }
}
