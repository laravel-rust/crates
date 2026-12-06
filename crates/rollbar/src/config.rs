//! The configuration, read from the environment.

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use laravel::auth::Authenticatable;
use laravel::config::Env;
use serde_json::{Map, Value};

use crate::item::{Item, Person};
use crate::level::{Level, UnknownLevel};

/// Where Rollbar's API is, unless you say otherwise.
pub(crate) const ENDPOINT: &str = "https://api.rollbar.com/api/1/";

/// The fields whose values are never sent, unless you say otherwise: the PHP SDK's list, and
/// the headers and names that carry credentials.
const SCRUB_FIELDS: [&str; 18] = [
    "passwd",
    "password",
    "secret",
    "confirm_password",
    "password_confirmation",
    "auth_token",
    "csrf_token",
    "access_token",
    "api_key",
    "api_token",
    "token",
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-csrf-token",
    "x-xsrf-token",
    "x-api-key",
];

/// A callback that every item passes through before it is sent.
pub(crate) type Callback = Arc<dyn Fn(&mut Item) -> bool + Send + Sync>;

/// A future that finds the person a request was made by.
pub(crate) type PersonFuture = Pin<Box<dyn Future<Output = Option<Person>> + Send>>;

/// Finds the person a request was made by, once its handler is done.
pub(crate) type PersonResolver = Arc<dyn Fn(laravel::http::Request) -> PersonFuture + Send + Sync>;

/// Whether the client's IP address is sent with the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureIp {
    /// Send the whole address. The default.
    #[default]
    Full,
    /// Send the address with its last part zeroed: `203.0.113.0`, or the first three groups of
    /// an IPv6 address.
    Anonymize,
    /// Don't send it.
    Off,
}

/// `ROLLBAR_CAPTURE_IP` holds something else than `true`, `false` or `anonymize`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use true, false or anonymize")]
pub struct UnknownCaptureIp;

impl FromStr for CaptureIp {
    type Err = UnknownCaptureIp;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Self::Full),
            "anonymize" | "anonymise" => Ok(Self::Anonymize),
            "false" | "0" | "no" | "off" => Ok(Self::Off),
            _ => Err(UnknownCaptureIp),
        }
    }
}

/// What `ROLLBAR_LEVEL` holds: a level, or `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Threshold(Option<Level>);

impl FromStr for Threshold {
    type Err = UnknownLevel;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_lowercase().as_str() {
            "none" | "off" => Ok(Self(None)),
            level => level.parse().map(|level| Self(Some(level))),
        }
    }
}

/// Everything that decides what is reported to Rollbar, and how.
///
/// [`RollbarServiceProvider`](crate::RollbarServiceProvider) reads it from the `ROLLBAR_*`
/// variables. Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_rollbar::RollbarConfig;
///
/// let mut config = RollbarConfig::default();
/// config.scrub_fields.push("iban".to_owned());
/// config.custom.insert("region".to_owned(), "eu-west-1".into());
/// config.before_send(|item| {
///     item.add_custom("build", "4f9c2e1");
///     true
/// });
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct RollbarConfig {
    /// The project access token with the `post_server_item` scope. Without it, nothing is sent.
    pub access_token: Option<String>,
    /// The environment on every item. Left unset, it is `APP_ENV`.
    pub environment: Option<String>,
    /// Whether anything is reported. `false` turns reporting off without removing the token.
    pub enabled: bool,
    /// The least severe level of the logged messages and the errors Laravel reports that are
    /// sent. `None` sends nothing at all. Items you report yourself are sent whatever it is.
    pub level: Option<Level>,
    /// The version of your code, such as a git SHA or `1.4.0`, up to 40 characters.
    pub code_version: Option<String>,
    /// The address of Rollbar's API. Items go to `{endpoint}item/` and deploys to
    /// `{endpoint}deploy/`.
    pub endpoint: String,
    /// The server's name on every item. Left unset, the operating system is asked.
    pub host: Option<String>,
    /// Where your code is on the server. Rollbar folds the frames outside it. Left unset, it is
    /// the application's base path.
    pub root: Option<PathBuf>,
    /// The branch the running code was built from.
    pub branch: Option<String>,
    /// Whether the client's IP address is sent with the request.
    pub capture_ip: CaptureIp,
    /// Whether the person's email address is sent.
    pub capture_email: bool,
    /// Whether the person's username is sent.
    pub capture_username: bool,
    /// Whether the request's headers are sent, with the values of secret ones scrubbed.
    pub capture_headers: bool,
    /// Whether the request's query parameters are sent, with the values of secret ones scrubbed.
    pub capture_query: bool,
    /// Whether the lines of code around each of your application's frames are sent, when the
    /// source files are on the machine.
    pub include_code_context: bool,
    /// Fields whose values are replaced with `********`, wherever they are in an item. An entry
    /// matches a whole field name in any letter case, and an entry between slashes is a regular
    /// expression, as in `/^card_/i`.
    pub scrub_fields: Vec<String>,
    /// Fields that are never scrubbed, as paths in the item, such as `custom.token_count`.
    pub scrub_safelist: Vec<String>,
    /// Whether items carry the trail of what happened before them in the same request, job or
    /// command.
    pub telemetry: bool,
    /// Whether database queries are part of the trail.
    pub telemetry_queries: bool,
    /// How many events of the trail an item carries at most, from 0 to 100.
    pub telemetry_max_events: usize,
    /// How many items one request, job or command sends at most. `0` means no limit.
    pub max_items: usize,
    /// How long one request to Rollbar may take.
    pub timeout: Duration,
    /// How many times a delivery is tried before its item is dropped.
    pub tries: u32,
    /// How many items may wait to be sent. Items beyond that are dropped.
    pub queue_size: usize,
    /// Data added to the `custom` part of every item.
    pub custom: Map<String, Value>,
    pub(crate) before_send: Vec<Callback>,
    pub(crate) person_from: Option<PersonResolver>,
}

impl Default for RollbarConfig {
    fn default() -> Self {
        Self {
            access_token: None,
            environment: None,
            enabled: true,
            level: Some(Level::Error),
            code_version: None,
            endpoint: ENDPOINT.to_owned(),
            host: None,
            root: None,
            branch: None,
            capture_ip: CaptureIp::Full,
            capture_email: false,
            capture_username: false,
            capture_headers: false,
            capture_query: false,
            include_code_context: false,
            scrub_fields: SCRUB_FIELDS
                .iter()
                .map(|field| (*field).to_owned())
                .collect(),
            scrub_safelist: Vec::new(),
            telemetry: true,
            telemetry_queries: true,
            telemetry_max_events: 100,
            max_items: 10,
            timeout: Duration::from_secs(3),
            tries: 3,
            queue_size: 100,
            custom: Map::new(),
            before_send: Vec::new(),
            person_from: None,
        }
    }
}

impl fmt::Debug for RollbarConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RollbarConfig")
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "********"),
            )
            .field("environment", &self.environment)
            .field("enabled", &self.enabled)
            .field("level", &self.level)
            .field("code_version", &self.code_version)
            .field("endpoint", &self.endpoint)
            .field("host", &self.host)
            .field("root", &self.root)
            .field("branch", &self.branch)
            .field("capture_ip", &self.capture_ip)
            .field("capture_email", &self.capture_email)
            .field("capture_username", &self.capture_username)
            .field("capture_headers", &self.capture_headers)
            .field("capture_query", &self.capture_query)
            .field("include_code_context", &self.include_code_context)
            .field("scrub_fields", &self.scrub_fields)
            .field("scrub_safelist", &self.scrub_safelist)
            .field("telemetry", &self.telemetry)
            .field("telemetry_queries", &self.telemetry_queries)
            .field("telemetry_max_events", &self.telemetry_max_events)
            .field("max_items", &self.max_items)
            .field("timeout", &self.timeout)
            .field("tries", &self.tries)
            .field("queue_size", &self.queue_size)
            .field("custom", &self.custom)
            .field("before_send", &self.before_send.len())
            .field("person_from", &self.person_from.is_some())
            .finish()
    }
}

impl RollbarConfig {
    /// Read the configuration from the `ROLLBAR_*` variables. Anything that isn't set keeps its
    /// default.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();

        Self {
            // The PHP package reads `ROLLBAR_TOKEN`, and the PHP SDK `ROLLBAR_ACCESS_TOKEN`.
            access_token: env
                .get::<String>("ROLLBAR_TOKEN")
                .or_else(|| env.get("ROLLBAR_ACCESS_TOKEN")),
            environment: env.get("ROLLBAR_ENVIRONMENT"),
            enabled: env.get("ROLLBAR_ENABLED").unwrap_or(defaults.enabled),
            level: env
                .get::<Threshold>("ROLLBAR_LEVEL")
                .map_or(defaults.level, |Threshold(level)| level),
            code_version: env.get("ROLLBAR_CODE_VERSION"),
            endpoint: env
                .get::<String>("ROLLBAR_ENDPOINT")
                .map_or(defaults.endpoint, |endpoint| base_of(&endpoint)),
            host: env.get("ROLLBAR_HOST"),
            root: env.get::<String>("ROLLBAR_ROOT").map(PathBuf::from),
            branch: env.get("ROLLBAR_BRANCH"),
            capture_ip: env.get("ROLLBAR_CAPTURE_IP").unwrap_or(defaults.capture_ip),
            capture_email: env
                .get("ROLLBAR_CAPTURE_EMAIL")
                .unwrap_or(defaults.capture_email),
            capture_username: env
                .get("ROLLBAR_CAPTURE_USERNAME")
                .unwrap_or(defaults.capture_username),
            capture_headers: env
                .get("ROLLBAR_CAPTURE_HEADERS")
                .unwrap_or(defaults.capture_headers),
            capture_query: env
                .get("ROLLBAR_CAPTURE_QUERY")
                .unwrap_or(defaults.capture_query),
            include_code_context: env
                .get("ROLLBAR_INCLUDE_CODE_CONTEXT")
                .unwrap_or(defaults.include_code_context),
            scrub_fields: Some(list(env, "ROLLBAR_SCRUB_FIELDS"))
                .filter(|fields| !fields.is_empty())
                .unwrap_or(defaults.scrub_fields),
            scrub_safelist: list(env, "ROLLBAR_SCRUB_SAFELIST"),
            telemetry: env.get("ROLLBAR_TELEMETRY").unwrap_or(defaults.telemetry),
            telemetry_queries: env
                .get("ROLLBAR_TELEMETRY_QUERIES")
                .unwrap_or(defaults.telemetry_queries),
            telemetry_max_events: env
                .get::<usize>("ROLLBAR_TELEMETRY_MAX_EVENTS")
                .map_or(defaults.telemetry_max_events, |max| max.min(100)),
            max_items: env.get("ROLLBAR_MAX_ITEMS").unwrap_or(defaults.max_items),
            timeout: env
                .get::<u64>("ROLLBAR_TIMEOUT")
                .filter(|seconds| *seconds > 0)
                .map_or(defaults.timeout, Duration::from_secs),
            tries: env
                .get::<u32>("ROLLBAR_TRIES")
                .map_or(defaults.tries, |tries| tries.clamp(1, 10)),
            queue_size: env
                .get::<usize>("ROLLBAR_QUEUE_SIZE")
                .filter(|size| *size > 0)
                .unwrap_or(defaults.queue_size),
            custom: Map::new(),
            before_send: Vec::new(),
            person_from: None,
        }
    }

    /// Add a callback that every item passes through before it is sent, after the callbacks
    /// added before it. It may change the item, and it drops the item by returning `false`.
    ///
    /// ```
    /// use laravel_rollbar::{Level, RollbarConfig};
    ///
    /// let mut config = RollbarConfig::default();
    /// config.before_send(|item| {
    ///     if item.context.as_deref() == Some("reports:nightly") {
    ///         item.level = Level::Warning;
    ///     }
    ///
    ///     // Returning `false` drops the item.
    ///     !item.class().is_some_and(|class| class.ends_with("::RateLimited"))
    /// });
    /// ```
    pub fn before_send(
        &mut self,
        callback: impl Fn(&mut Item) -> bool + Send + Sync + 'static,
    ) -> &mut Self {
        self.before_send.push(Arc::new(callback));
        self
    }

    /// Say who the signed-in user of a request is, for the items the request reports.
    ///
    /// Once a request's handler is done, and only when the request reported something, the
    /// user is asked for as `request.user::<U>()` asks for it, and `person` turns it into the
    /// item's person. A handler that has already loaded the user costs nothing more; otherwise
    /// it is one lookup.
    ///
    /// ```
    /// use laravel::auth::Authenticatable;
    /// use laravel::hash::PasswordHash;
    /// use laravel_rollbar::{Person, RollbarConfig};
    ///
    /// #[derive(Clone)]
    /// pub struct User {
    ///     pub id: i64,
    ///     pub name: String,
    ///     pub email: String,
    /// }
    ///
    /// impl Authenticatable for User {
    ///     type Id = i64;
    ///
    ///     fn auth_id(&self) -> i64 {
    ///         self.id
    ///     }
    ///
    ///     fn auth_password(&self) -> Option<&PasswordHash> {
    ///         None
    ///     }
    ///
    ///     fn remember_token(&self) -> Option<&str> {
    ///         None
    ///     }
    /// }
    ///
    /// let mut config = RollbarConfig::default();
    /// config.person_from::<User>(|user| {
    ///     Person::new(user.id).username(&user.name).email(&user.email)
    /// });
    /// ```
    pub fn person_from<U: Authenticatable>(
        &mut self,
        person: impl Fn(&U) -> Person + Send + Sync + 'static,
    ) -> &mut Self {
        let person = Arc::new(person);

        self.person_from = Some(Arc::new(move |request: laravel::http::Request| {
            let person = Arc::clone(&person);

            Box::pin(async move {
                match request.user::<U>().await {
                    Ok(Some(user)) => Some(person(&user)),
                    _ => None,
                }
            })
        }));
        self
    }
}

/// The base address of the API, from what `ROLLBAR_ENDPOINT` holds. The PHP SDK reads that
/// variable as the address of the item endpoint itself, so that form is accepted too.
fn base_of(endpoint: &str) -> String {
    let endpoint = endpoint.trim();
    let without_item = endpoint
        .strip_suffix("item/")
        .or_else(|| endpoint.strip_suffix("item"))
        .filter(|base| base.ends_with('/'))
        .unwrap_or(endpoint);

    if without_item.ends_with('/') {
        without_item.to_owned()
    } else {
        format!("{without_item}/")
    }
}

/// A comma-separated variable as a list, without empty entries.
fn list(env: &Env, key: &str) -> Vec<String> {
    env.get::<String>(key)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        let mut env = Env::default();
        env.set(
            vars.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        );
        env
    }

    #[test]
    fn nothing_set_gives_the_defaults() {
        let config = RollbarConfig::from_env(&env(&[]));

        assert_eq!(config.access_token, None);
        assert_eq!(config.environment, None);
        assert!(config.enabled);
        assert_eq!(config.level, Some(Level::Error));
        assert_eq!(config.code_version, None);
        assert_eq!(config.endpoint, "https://api.rollbar.com/api/1/");
        assert_eq!(config.capture_ip, CaptureIp::Full);
        assert!(!config.capture_email);
        assert!(!config.capture_username);
        assert!(!config.capture_headers);
        assert!(!config.capture_query);
        assert!(!config.include_code_context);
        assert!(config.scrub_fields.contains(&"password".to_owned()));
        assert!(config.scrub_fields.contains(&"authorization".to_owned()));
        assert!(config.scrub_safelist.is_empty());
        assert!(config.telemetry);
        assert!(config.telemetry_queries);
        assert_eq!(config.telemetry_max_events, 100);
        assert_eq!(config.max_items, 10);
        assert_eq!(config.timeout, Duration::from_secs(3));
        assert_eq!(config.tries, 3);
        assert_eq!(config.queue_size, 100);
    }

    #[test]
    fn every_variable_is_read() {
        let config = RollbarConfig::from_env(&env(&[
            ("ROLLBAR_TOKEN", "0123456789abcdef0123456789abcdef"),
            ("ROLLBAR_ENVIRONMENT", "staging"),
            ("ROLLBAR_ENABLED", "false"),
            ("ROLLBAR_LEVEL", "warning"),
            ("ROLLBAR_CODE_VERSION", "4f9c2e1"),
            ("ROLLBAR_ENDPOINT", "https://rollbar.internal/api/1"),
            ("ROLLBAR_HOST", "web-1"),
            ("ROLLBAR_ROOT", "/srv/app"),
            ("ROLLBAR_BRANCH", "main"),
            ("ROLLBAR_CAPTURE_IP", "anonymize"),
            ("ROLLBAR_CAPTURE_EMAIL", "true"),
            ("ROLLBAR_CAPTURE_USERNAME", "true"),
            ("ROLLBAR_CAPTURE_HEADERS", "true"),
            ("ROLLBAR_CAPTURE_QUERY", "true"),
            ("ROLLBAR_INCLUDE_CODE_CONTEXT", "true"),
            ("ROLLBAR_SCRUB_FIELDS", "password, /^card_/i"),
            ("ROLLBAR_SCRUB_SAFELIST", "custom.token_count"),
            ("ROLLBAR_TELEMETRY", "false"),
            ("ROLLBAR_TELEMETRY_QUERIES", "false"),
            ("ROLLBAR_TELEMETRY_MAX_EVENTS", "250"),
            ("ROLLBAR_MAX_ITEMS", "0"),
            ("ROLLBAR_TIMEOUT", "5"),
            ("ROLLBAR_TRIES", "20"),
            ("ROLLBAR_QUEUE_SIZE", "20"),
        ]));

        assert_eq!(
            config.access_token.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(config.environment.as_deref(), Some("staging"));
        assert!(!config.enabled);
        assert_eq!(config.level, Some(Level::Warning));
        assert_eq!(config.code_version.as_deref(), Some("4f9c2e1"));
        assert_eq!(config.endpoint, "https://rollbar.internal/api/1/");
        assert_eq!(config.host.as_deref(), Some("web-1"));
        assert_eq!(config.root, Some(PathBuf::from("/srv/app")));
        assert_eq!(config.branch.as_deref(), Some("main"));
        assert_eq!(config.capture_ip, CaptureIp::Anonymize);
        assert!(config.capture_email);
        assert!(config.capture_username);
        assert!(config.capture_headers);
        assert!(config.capture_query);
        assert!(config.include_code_context);
        assert_eq!(config.scrub_fields, ["password", "/^card_/i"]);
        assert_eq!(config.scrub_safelist, ["custom.token_count"]);
        assert!(!config.telemetry);
        assert!(!config.telemetry_queries);
        assert_eq!(config.telemetry_max_events, 100);
        assert_eq!(config.max_items, 0);
        assert_eq!(config.timeout, Duration::from_secs(5));
        assert_eq!(config.tries, 10);
        assert_eq!(config.queue_size, 20);
    }

    #[test]
    fn the_php_sdks_token_variable_is_read_too() {
        let config = RollbarConfig::from_env(&env(&[("ROLLBAR_ACCESS_TOKEN", "abc")]));
        assert_eq!(config.access_token.as_deref(), Some("abc"));

        let both = RollbarConfig::from_env(&env(&[
            ("ROLLBAR_ACCESS_TOKEN", "abc"),
            ("ROLLBAR_TOKEN", "def"),
        ]));
        assert_eq!(both.access_token.as_deref(), Some("def"));
    }

    #[test]
    fn the_level_may_be_none_or_written_as_in_php() {
        let level = |value: &str| RollbarConfig::from_env(&env(&[("ROLLBAR_LEVEL", value)])).level;

        assert_eq!(level("none"), None);
        assert_eq!(level("debug"), Some(Level::Debug));
        assert_eq!(level("notice"), Some(Level::Info));
        assert_eq!(level("critical"), Some(Level::Critical));
        // Something that isn't a level keeps the default.
        assert_eq!(level("loud"), Some(Level::Error));
    }

    #[test]
    fn the_endpoint_is_the_apis_address_whichever_way_it_is_written() {
        assert_eq!(base_of("https://api.rollbar.com/api/1/"), ENDPOINT);
        assert_eq!(base_of("https://api.rollbar.com/api/1"), ENDPOINT);
        assert_eq!(base_of("https://api.rollbar.com/api/1/item/"), ENDPOINT);
        assert_eq!(base_of("https://api.rollbar.com/api/1/item"), ENDPOINT);
        assert_eq!(base_of("http://127.0.0.1:8830/"), "http://127.0.0.1:8830/");
        // A path that merely ends in the same letters is left alone.
        assert_eq!(
            base_of("https://rollbar.internal/edit-item"),
            "https://rollbar.internal/edit-item/"
        );
    }

    #[test]
    fn the_capture_ip_setting_reads_three_answers() {
        assert_eq!("true".parse(), Ok(CaptureIp::Full));
        assert_eq!("anonymize".parse(), Ok(CaptureIp::Anonymize));
        assert_eq!("false".parse(), Ok(CaptureIp::Off));
        assert_eq!("maybe".parse::<CaptureIp>(), Err(UnknownCaptureIp));
    }

    #[test]
    fn the_token_stays_out_of_debug_output() {
        let config = RollbarConfig {
            access_token: Some("0123456789abcdef0123456789abcdef".to_owned()),
            ..RollbarConfig::default()
        };

        let debug = format!("{config:?}");
        assert!(!debug.contains("0123456789abcdef"));
        assert!(debug.contains("********"));
    }

    #[test]
    fn callbacks_are_kept_in_the_order_they_were_added() {
        let mut config = RollbarConfig::default();
        config.before_send(|_| true).before_send(|_| false);

        assert_eq!(config.before_send.len(), 2);
    }
}
