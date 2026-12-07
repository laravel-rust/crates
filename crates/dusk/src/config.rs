//! The configuration, read from the environment.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use laravel::config::Env;

/// The size of Chrome's window, in CSS pixels: `1920,1080` or `1920x1080`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowSize {
    /// The window's width.
    pub width: u32,
    /// The window's height, browser toolbar included.
    pub height: u32,
}

impl WindowSize {
    /// A window of `width` by `height`.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

impl fmt::Display for WindowSize {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{},{}", self.width, self.height)
    }
}

/// `DUSK_WINDOW_SIZE` isn't a width and a height.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("write the window size as width,height, as in 1920,1080")]
pub struct InvalidWindowSize;

impl FromStr for WindowSize {
    type Err = InvalidWindowSize;

    fn from_str(size: &str) -> Result<Self, Self::Err> {
        let (width, height) = size
            .trim()
            .split_once([',', 'x', 'X'])
            .ok_or(InvalidWindowSize)?;
        let width: u32 = width.trim().parse().map_err(|_| InvalidWindowSize)?;
        let height: u32 = height.trim().parse().map_err(|_| InvalidWindowSize)?;
        if width == 0 || height == 0 {
            return Err(InvalidWindowSize);
        }

        Ok(Self { width, height })
    }
}

/// Which ports Dusk may listen on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Ports {
    /// Any free port the operating system picks. The default.
    #[default]
    Any,
    /// This port, for the application's server.
    One(u16),
    /// The first free port of this range, from the first to the last port. The application's
    /// server and every Chrome take their ports from it.
    Range(u16, u16),
}

impl Ports {
    /// The ports to try, in order, or `None` for any port.
    pub(crate) fn candidates(self) -> Option<std::ops::RangeInclusive<u16>> {
        match self {
            Self::Any => None,
            Self::One(port) => Some(port..=port),
            Self::Range(first, last) => Some(first..=last),
        }
    }
}

impl fmt::Display for Ports {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => formatter.write_str("0"),
            Self::One(port) => write!(formatter, "{port}"),
            Self::Range(first, last) => write!(formatter, "{first}-{last}"),
        }
    }
}

/// `DUSK_PORT` isn't `0`, a port, or a range of ports.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("use 0 for any free port, a port such as 8000, or a range such as 8000-8099")]
pub struct InvalidPorts;

impl FromStr for Ports {
    type Err = InvalidPorts;

    fn from_str(ports: &str) -> Result<Self, Self::Err> {
        let ports = ports.trim();
        if let Some((first, last)) = ports.split_once('-') {
            let first: u16 = first.trim().parse().map_err(|_| InvalidPorts)?;
            let last: u16 = last.trim().parse().map_err(|_| InvalidPorts)?;
            if first == 0 || last < first {
                return Err(InvalidPorts);
            }
            return Ok(Self::Range(first, last));
        }

        match ports.parse::<u16>().map_err(|_| InvalidPorts)? {
            0 => Ok(Self::Any),
            port => Ok(Self::One(port)),
        }
    }
}

/// Chrome's extra command-line arguments, separated by spaces.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Arguments(Vec<String>);

impl FromStr for Arguments {
    type Err = std::convert::Infallible;

    fn from_str(arguments: &str) -> Result<Self, Self::Err> {
        Ok(Self(
            arguments.split_whitespace().map(str::to_owned).collect(),
        ))
    }
}

/// The sizes [`Browser::responsive_screenshots`](crate::Browser::responsive_screenshots) takes
/// screenshots at, as Dusk's `$responsiveScreenSizes` has them.
fn responsive_sizes() -> Vec<(String, WindowSize)> {
    [
        ("xs", 360, 640),
        ("sm", 640, 360),
        ("md", 768, 1024),
        ("lg", 1024, 768),
        ("xl", 1280, 1024),
        ("2xl", 1536, 864),
    ]
    .into_iter()
    .map(|(name, width, height)| (name.to_owned(), WindowSize::new(width, height)))
    .collect()
}

/// Everything that decides how Dusk serves your application and drives Chrome.
///
/// [`DuskServiceProvider`](crate::DuskServiceProvider) reads it from the environment. Change it
/// in your application's `with_config` callback:
///
/// ```
/// use laravel_dusk::{DuskConfig, WindowSize};
///
/// let mut config = DuskConfig::default();
/// config.window_size = WindowSize::new(1280, 800);
/// config.wait_seconds = 10;
/// config.elements.push(("@menu".to_owned(), "nav [data-menu]".to_owned()));
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DuskConfig {
    /// Whether Chrome runs without a window. `DUSK_HEADLESS_DISABLED=true` shows the window.
    pub headless: bool,
    /// Whether the window starts maximized instead of at [`window_size`](Self::window_size).
    pub start_maximized: bool,
    /// The size of the window, browser toolbar included.
    pub window_size: WindowSize,
    /// Chrome's executable. Left unset, Dusk looks for Chrome or Chromium where they're
    /// usually installed.
    pub chrome_binary: Option<PathBuf>,
    /// More command-line arguments for Chrome, such as `--disable-dev-shm-usage`.
    pub chrome_arguments: Vec<String>,
    /// The address the application's server listens on.
    pub host: String,
    /// The ports Dusk may listen on.
    pub port: Ports,
    /// How many seconds a wait, such as `wait_for`, waits before it fails.
    pub wait_seconds: u64,
    /// Whether a wait pauses for a moment before it first looks, as Dusk's waits do.
    pub pause_before_waiting: bool,
    /// Where screenshots are saved. A relative path starts at the application's directory.
    pub screenshots_path: PathBuf,
    /// Where console logs are saved.
    pub console_path: PathBuf,
    /// Where page sources are saved.
    pub source_path: PathBuf,
    /// Whether the screenshot of a failure shows the whole page rather than the window.
    pub fit_on_failure: bool,
    /// The HTML attribute that `@name` selectors look for.
    pub selector_attribute: String,
    /// The path that Dusk's own routes start with.
    pub path: String,
    /// Console messages that contain one of these are left out of saved logs and of
    /// [`assert_no_console_errors`](crate::Browser::assert_no_console_errors).
    pub ignore_console_messages: Vec<String>,
    /// Selector shortcuts for every page, such as `("@menu", "nav [data-menu]")`. A
    /// [page](crate::Page)'s own shortcuts come first.
    pub elements: Vec<(String, String)>,
    /// The sizes [`responsive_screenshots`](crate::Browser::responsive_screenshots) uses, by
    /// name.
    pub responsive_sizes: Vec<(String, WindowSize)>,
}

impl Default for DuskConfig {
    fn default() -> Self {
        Self {
            headless: true,
            start_maximized: false,
            window_size: WindowSize::new(1920, 1080),
            chrome_binary: None,
            chrome_arguments: Vec::new(),
            host: "127.0.0.1".to_owned(),
            port: Ports::Any,
            wait_seconds: 5,
            pause_before_waiting: true,
            screenshots_path: PathBuf::from("tests/browser/screenshots"),
            console_path: PathBuf::from("tests/browser/console"),
            source_path: PathBuf::from("tests/browser/source"),
            fit_on_failure: true,
            selector_attribute: "dusk".to_owned(),
            path: "_dusk".to_owned(),
            ignore_console_messages: vec!["favicon.ico".to_owned()],
            elements: Vec::new(),
            responsive_sizes: responsive_sizes(),
        }
    }
}

impl DuskConfig {
    /// Read the configuration from the `DUSK_*` variables.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();

        Self {
            headless: !env.get::<bool>("DUSK_HEADLESS_DISABLED").unwrap_or(false),
            start_maximized: env.get::<bool>("DUSK_START_MAXIMIZED").unwrap_or(false),
            window_size: env.get("DUSK_WINDOW_SIZE").unwrap_or(defaults.window_size),
            chrome_binary: env.get::<String>("DUSK_CHROME_BINARY").map(PathBuf::from),
            chrome_arguments: env
                .get::<Arguments>("DUSK_CHROME_ARGUMENTS")
                .map_or_else(Vec::new, |arguments| arguments.0),
            host: env.get("DUSK_HOST").unwrap_or(defaults.host),
            port: env.get("DUSK_PORT").unwrap_or_default(),
            wait_seconds: env
                .get("DUSK_WAIT_SECONDS")
                .unwrap_or(defaults.wait_seconds),
            screenshots_path: env
                .get::<String>("DUSK_SCREENSHOTS_PATH")
                .map_or(defaults.screenshots_path, PathBuf::from),
            console_path: env
                .get::<String>("DUSK_CONSOLE_PATH")
                .map_or(defaults.console_path, PathBuf::from),
            source_path: env
                .get::<String>("DUSK_SOURCE_PATH")
                .map_or(defaults.source_path, PathBuf::from),
            selector_attribute: env
                .get("DUSK_SELECTOR_ATTRIBUTE")
                .unwrap_or(defaults.selector_attribute),
            path: env
                .get::<String>("DUSK_PATH")
                .map(|path| path.trim_matches('/').to_owned())
                .filter(|path| !path.is_empty())
                .unwrap_or(defaults.path),
            ..defaults
        }
    }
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
    fn window_sizes_are_read_with_a_comma_or_an_x() {
        assert_eq!("1280,800".parse(), Ok(WindowSize::new(1280, 800)));
        assert_eq!(" 1280 x 800 ".parse(), Ok(WindowSize::new(1280, 800)));
        assert_eq!("1280".parse::<WindowSize>(), Err(InvalidWindowSize));
        assert_eq!("0,800".parse::<WindowSize>(), Err(InvalidWindowSize));
    }

    #[test]
    fn ports_are_any_one_or_a_range() {
        assert_eq!("0".parse(), Ok(Ports::Any));
        assert_eq!("8000".parse(), Ok(Ports::One(8000)));
        assert_eq!("8000-8099".parse(), Ok(Ports::Range(8000, 8099)));
        assert_eq!("8099-8000".parse::<Ports>(), Err(InvalidPorts));
        assert_eq!("0-10".parse::<Ports>(), Err(InvalidPorts));
        assert_eq!("eighty".parse::<Ports>(), Err(InvalidPorts));
        assert_eq!(Ports::Range(8000, 8099).to_string(), "8000-8099");
    }

    #[test]
    fn the_environment_sets_every_variable() {
        let env = env(&[
            ("DUSK_HEADLESS_DISABLED", "true"),
            ("DUSK_START_MAXIMIZED", "1"),
            ("DUSK_WINDOW_SIZE", "1024x768"),
            ("DUSK_CHROME_BINARY", "/opt/chrome/chrome"),
            (
                "DUSK_CHROME_ARGUMENTS",
                "--disable-dev-shm-usage  --lang=fr",
            ),
            ("DUSK_HOST", "0.0.0.0"),
            ("DUSK_PORT", "8880-8889"),
            ("DUSK_WAIT_SECONDS", "12"),
            ("DUSK_SCREENSHOTS_PATH", "storage/screenshots"),
            ("DUSK_CONSOLE_PATH", "storage/console"),
            ("DUSK_SOURCE_PATH", "storage/source"),
            ("DUSK_SELECTOR_ATTRIBUTE", "data-dusk"),
            ("DUSK_PATH", "/_browser/"),
        ]);
        let config = DuskConfig::from_env(&env);

        assert!(!config.headless);
        assert!(config.start_maximized);
        assert_eq!(config.window_size, WindowSize::new(1024, 768));
        assert_eq!(
            config.chrome_binary,
            Some(PathBuf::from("/opt/chrome/chrome"))
        );
        assert_eq!(
            config.chrome_arguments,
            ["--disable-dev-shm-usage", "--lang=fr"]
        );
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.port, Ports::Range(8880, 8889));
        assert_eq!(config.wait_seconds, 12);
        assert_eq!(
            config.screenshots_path,
            PathBuf::from("storage/screenshots")
        );
        assert_eq!(config.console_path, PathBuf::from("storage/console"));
        assert_eq!(config.source_path, PathBuf::from("storage/source"));
        assert_eq!(config.selector_attribute, "data-dusk");
        assert_eq!(config.path, "_browser");
    }

    #[test]
    fn without_variables_the_defaults_apply() {
        let config = DuskConfig::from_env(&env(&[]));

        assert!(config.headless);
        assert!(!config.start_maximized);
        assert_eq!(config.window_size, WindowSize::new(1920, 1080));
        assert_eq!(config.port, Ports::Any);
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.wait_seconds, 5);
        assert_eq!(config.selector_attribute, "dusk");
        assert_eq!(config.path, "_dusk");
        assert_eq!(config.responsive_sizes.len(), 6);
    }
}
