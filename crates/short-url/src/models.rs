use laravel::model::{BelongsTo, HasMany, model};
use laravel::time::Timestamp;

use crate::Tracking;

/// A short URL and where it leads.
#[model]
pub struct ShortUrl {
    /// The row's ID.
    pub id: i64,
    /// Where a visitor is sent.
    pub destination_url: String,
    /// The part of the short URL that identifies it.
    pub url_key: String,
    /// The whole short URL, as the default route serves it.
    pub default_short_url: String,
    /// Whether the short URL stops working after its first visit.
    #[default]
    pub single_use: bool,
    /// Whether the query string of a visit is passed on to the destination.
    #[default]
    pub forward_query_params: bool,
    /// Whether visits are recorded.
    #[default]
    pub track_visits: bool,
    /// The HTTP status of the redirect.
    #[default]
    pub redirect_status_code: i32,
    /// Whether a visit's IP address is recorded.
    #[default]
    pub track_ip_address: bool,
    /// Whether a visit's operating system is recorded.
    #[default]
    pub track_operating_system: bool,
    /// Whether the version of a visit's operating system is recorded.
    #[default]
    pub track_operating_system_version: bool,
    /// Whether a visit's browser is recorded.
    #[default]
    pub track_browser: bool,
    /// Whether the version of a visit's browser is recorded.
    #[default]
    pub track_browser_version: bool,
    /// Whether the page a visit came from is recorded.
    #[default]
    pub track_referer_url: bool,
    /// Whether a visit's kind of device is recorded.
    #[default]
    pub track_device_type: bool,
    /// When the short URL starts working.
    pub activated_at: Option<Timestamp>,
    /// When the short URL stops working.
    pub deactivated_at: Option<Timestamp>,
    /// When the row was created.
    pub created_at: Timestamp,
    /// When the row was last changed.
    pub updated_at: Timestamp,

    /// The recorded visits.
    #[has_many]
    pub visits: HasMany<ShortUrlVisit>,
}

/// One visit to a short URL.
#[model]
pub struct ShortUrlVisit {
    /// The row's ID.
    pub id: i64,
    /// The ID of the short URL that was visited.
    pub short_url_id: i64,
    /// The visitor's IP address.
    pub ip_address: Option<String>,
    /// The visitor's operating system, such as `Mac OSX` or `Android`.
    pub operating_system: Option<String>,
    /// The version of the operating system.
    pub operating_system_version: Option<String>,
    /// The visitor's browser, such as `Chrome`.
    pub browser: Option<String>,
    /// The version of the browser.
    pub browser_version: Option<String>,
    /// The page the visitor came from.
    pub referer_url: Option<String>,
    /// The kind of device: `desktop`, `mobile`, `tablet` or `robot`.
    pub device_type: Option<String>,
    /// When the visit happened.
    pub visited_at: Timestamp,
    /// When the row was created.
    pub created_at: Timestamp,
    /// When the row was last changed.
    pub updated_at: Timestamp,

    /// The short URL that was visited.
    #[belongs_to]
    pub short_url: BelongsTo<ShortUrl>,
}

impl ShortUrl {
    /// The short URL with this key, if there is one.
    ///
    /// # Errors
    ///
    /// Returns an error when the database can't be queried.
    pub async fn find_by_key(key: &str) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::url_key.eq(key)).await
    }

    /// Every short URL that leads to this destination, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error when the database can't be queried.
    pub async fn find_by_destination_url(destination_url: &str) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::destination_url.eq(destination_url))
            .order_by(Self::id)
            .get()
            .await
    }

    /// Whether anything about a visitor is recorded.
    #[must_use]
    pub fn tracking_enabled(&self) -> bool {
        self.track_visits
    }

    /// What is recorded about a visit when tracking is enabled.
    #[must_use]
    pub fn tracking(&self) -> Tracking {
        Tracking {
            enabled: self.track_visits,
            ip_address: self.track_ip_address,
            operating_system: self.track_operating_system,
            operating_system_version: self.track_operating_system_version,
            browser: self.track_browser,
            browser_version: self.track_browser_version,
            referer_url: self.track_referer_url,
            device_type: self.track_device_type,
        }
    }

    /// The names of the fields that are recorded about a visit when tracking is enabled, such
    /// as `ip_address` and `browser`.
    #[must_use]
    pub fn tracking_fields(&self) -> Vec<&'static str> {
        [
            (self.track_ip_address, "ip_address"),
            (self.track_operating_system, "operating_system"),
            (
                self.track_operating_system_version,
                "operating_system_version",
            ),
            (self.track_browser, "browser"),
            (self.track_browser_version, "browser_version"),
            (self.track_referer_url, "referer_url"),
            (self.track_device_type, "device_type"),
        ]
        .into_iter()
        .filter_map(|(tracked, field)| tracked.then_some(field))
        .collect()
    }

    /// Whether the short URL works at this moment: it has been activated and hasn't been
    /// deactivated. A single-use short URL that was already visited still counts as active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        let now = laravel::now().timestamp();

        self.activated_at.is_some_and(|activated| activated <= now)
            && self
                .deactivated_at
                .is_none_or(|deactivated| now <= deactivated)
    }
}
