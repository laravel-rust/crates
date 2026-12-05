use laravel::model::create;
use laravel::time::Timestamp;

use crate::{Error, ShortUrl, ShortUrlConfig, key};

/// How many keys of one length are tried before a longer one is.
const ATTEMPTS_PER_LENGTH: usize = 8;

/// How many characters longer than the configured length a generated key may get.
const EXTRA_LENGTH: usize = 4;

/// Start a short URL for a destination. Finish it with [`make`](Builder::make):
///
/// ```no_run
/// use laravel_short_url::shorten;
///
/// # async fn example() -> laravel::Result<()> {
/// let short_url = shorten("https://destination.com/a/long/path").make().await?;
///
/// println!("{}", short_url.default_short_url);
/// # Ok(())
/// # }
/// ```
pub fn shorten(destination_url: impl Into<String>) -> Builder {
    Builder {
        destination_url: destination_url.into(),
        url_key: None,
        single_use: false,
        secure: None,
        forward_query_params: None,
        redirect_status_code: 301,
        activated_at: None,
        deactivated_at: None,
        track_visits: None,
        track_ip_address: None,
        track_operating_system: None,
        track_operating_system_version: None,
        track_browser: None,
        track_browser_version: None,
        track_referer_url: None,
        track_device_type: None,
    }
}

/// A short URL that is being put together. [`shorten`] starts one.
///
/// What isn't set here comes from the [configuration](ShortUrlConfig).
#[derive(Debug, Clone)]
#[must_use = "a short URL isn't stored until `make` is awaited"]
pub struct Builder {
    destination_url: String,
    url_key: Option<String>,
    single_use: bool,
    secure: Option<bool>,
    forward_query_params: Option<bool>,
    redirect_status_code: u16,
    activated_at: Option<Timestamp>,
    deactivated_at: Option<Timestamp>,
    track_visits: Option<bool>,
    track_ip_address: Option<bool>,
    track_operating_system: Option<bool>,
    track_operating_system_version: Option<bool>,
    track_browser: Option<bool>,
    track_browser_version: Option<bool>,
    track_referer_url: Option<bool>,
    track_device_type: Option<bool>,
}

impl Builder {
    /// Use a key of your own instead of a random one. Letters, digits, `-`, `_`, `.` and `~`
    /// are allowed, and no other short URL may have it.
    pub fn url_key(mut self, key: impl Into<String>) -> Self {
        self.url_key = Some(key.into());
        self
    }

    /// Let the short URL be visited once. Every visit after the first gets a `404`.
    pub fn single_use(mut self) -> Self {
        self.single_use = true;
        self
    }

    /// Whether a destination that starts with `http://` is stored as `https://`.
    pub fn secure(mut self, secure: bool) -> Self {
        self.secure = Some(secure);
        self
    }

    /// Whether the query string of a visit is passed on to the destination.
    pub fn forward_query_params(mut self, forward: bool) -> Self {
        self.forward_query_params = Some(forward);
        self
    }

    /// The HTTP status of the redirect: 301, 302, 303, 307 or 308. It is 301 unless set.
    pub fn redirect_status_code(mut self, status: u16) -> Self {
        self.redirect_status_code = status;
        self
    }

    /// When the short URL starts working. It works at once unless set.
    pub fn activate_at(mut self, moment: impl Into<Timestamp>) -> Self {
        self.activated_at = Some(moment.into());
        self
    }

    /// When the short URL stops working. It works until deleted unless set.
    pub fn deactivate_at(mut self, moment: impl Into<Timestamp>) -> Self {
        self.deactivated_at = Some(moment.into());
        self
    }

    /// Whether anything about a visitor is recorded. Without it the other tracking options
    /// record nothing, and a visit is stored with its time alone.
    pub fn track_visits(mut self, track: bool) -> Self {
        self.track_visits = Some(track);
        self
    }

    /// Whether a visit's IP address is recorded.
    pub fn track_ip_address(mut self, track: bool) -> Self {
        self.track_ip_address = Some(track);
        self
    }

    /// Whether a visit's operating system is recorded.
    pub fn track_operating_system(mut self, track: bool) -> Self {
        self.track_operating_system = Some(track);
        self
    }

    /// Whether the version of a visit's operating system is recorded.
    pub fn track_operating_system_version(mut self, track: bool) -> Self {
        self.track_operating_system_version = Some(track);
        self
    }

    /// Whether a visit's browser is recorded.
    pub fn track_browser(mut self, track: bool) -> Self {
        self.track_browser = Some(track);
        self
    }

    /// Whether the version of a visit's browser is recorded.
    pub fn track_browser_version(mut self, track: bool) -> Self {
        self.track_browser_version = Some(track);
        self
    }

    /// Whether the page a visit came from is recorded.
    pub fn track_referer_url(mut self, track: bool) -> Self {
        self.track_referer_url = Some(track);
        self
    }

    /// Whether a visit's kind of device is recorded.
    pub fn track_device_type(mut self, track: bool) -> Self {
        self.track_device_type = Some(track);
        self
    }

    /// Store the short URL and return it.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when the destination, the key, the status or the times aren't
    /// usable, and the database's error when the row can't be stored.
    pub async fn make(self) -> laravel::Result<ShortUrl> {
        let (config, app_url) = {
            let config = laravel::config();
            let short_urls = config
                .get::<ShortUrlConfig>()
                .ok_or(Error::ProviderNotRegistered)?
                .clone();

            (short_urls, config.app.url.clone())
        };

        let destination_url = self.destination(&config)?;

        if ![301, 302, 303, 307, 308].contains(&self.redirect_status_code) {
            return Err(Error::InvalidStatusCode(self.redirect_status_code).into());
        }

        let now = laravel::now().timestamp();

        if self.activated_at.is_some_and(|activated| activated < now) {
            return Err(Error::ActivationInPast.into());
        }
        let activated_at = self.activated_at.unwrap_or(now);

        if let Some(deactivated) = self.deactivated_at {
            if deactivated < now {
                return Err(Error::DeactivationInPast.into());
            }
            if deactivated < activated_at {
                return Err(Error::DeactivationBeforeActivation.into());
            }
        }

        let url_key = match &self.url_key {
            Some(chosen) => {
                key::validate(chosen)?;

                if ShortUrl::find_by_key(chosen).await?.is_some() {
                    return Err(Error::KeyTaken(chosen.clone()).into());
                }

                chosen.clone()
            }
            None => free_key(&config).await?,
        };

        let tracking = config.tracking;

        create!(ShortUrl {
            destination_url,
            default_short_url: config.short_url(&app_url, &url_key),
            url_key,
            single_use: self.single_use,
            forward_query_params: self
                .forward_query_params
                .unwrap_or(config.forward_query_params),
            track_visits: self.track_visits.unwrap_or(tracking.enabled),
            redirect_status_code: i32::from(self.redirect_status_code),
            track_ip_address: self.track_ip_address.unwrap_or(tracking.ip_address),
            track_operating_system: self
                .track_operating_system
                .unwrap_or(tracking.operating_system),
            track_operating_system_version: self
                .track_operating_system_version
                .unwrap_or(tracking.operating_system_version),
            track_browser: self.track_browser.unwrap_or(tracking.browser),
            track_browser_version: self
                .track_browser_version
                .unwrap_or(tracking.browser_version),
            track_referer_url: self.track_referer_url.unwrap_or(tracking.referer_url),
            track_device_type: self.track_device_type.unwrap_or(tracking.device_type),
            activated_at,
            deactivated_at: self.deactivated_at,
        })
        .await
    }

    /// The destination as it is stored: checked against the allowed schemes, and moved to
    /// `https://` when that is asked for.
    fn destination(&self, config: &ShortUrlConfig) -> Result<String, Error> {
        let destination = self.destination_url.trim();

        let scheme = config
            .allowed_url_schemes
            .iter()
            .find(|scheme| {
                destination
                    .get(..scheme.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
            })
            .ok_or_else(|| Error::DisallowedDestination {
                allowed: config.allowed_url_schemes.clone(),
            })?;

        let rest = &destination[scheme.len()..];
        if rest.is_empty() || rest.starts_with(['/', '?', '#']) {
            return Err(Error::EmptyDestination);
        }

        if self.secure.unwrap_or(config.enforce_https) && scheme.eq_ignore_ascii_case("http://") {
            return Ok(format!("https://{rest}"));
        }

        Ok(destination.to_owned())
    }
}

/// A random key no short URL has yet. When the configured length is nearly used up, a
/// longer key is tried.
async fn free_key(config: &ShortUrlConfig) -> laravel::Result<String> {
    let alphabet: Vec<char> = config.alphabet.chars().collect();

    for length in config.key_length..=config.key_length + EXTRA_LENGTH {
        for _ in 0..ATTEMPTS_PER_LENGTH {
            let candidate = key::random_key(&alphabet, length);

            if ShortUrl::find_by_key(&candidate).await?.is_none() {
                return Ok(candidate);
            }
        }
    }

    Err(Error::NoFreeKey.into())
}
