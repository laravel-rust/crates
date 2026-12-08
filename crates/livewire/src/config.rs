//! The configuration, read from the environment.

use laravel::config::Env;

/// How Livewire serves components, read from the `LIVEWIRE_*` variables.
///
/// [`LivewireServiceProvider`](crate::LivewireServiceProvider) reads it from the environment.
/// Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_livewire::LivewireConfig;
///
/// let mut config = LivewireConfig::default();
/// assert_eq!(config.update_uri, "/livewire/update");
/// assert_eq!(config.layout, "layouts.app");
///
/// config.layout = "layouts.dashboard".to_owned();
/// config.max_payload_kilobytes = 256;
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivewireConfig {
    /// The path of the endpoint that updates components, `LIVEWIRE_UPDATE_URI`.
    pub update_uri: String,

    /// The directory of the views that components without a `render` method render, as a view
    /// name: `livewire` makes the `counter` component render `livewire.counter`.
    /// `LIVEWIRE_VIEW_PREFIX`.
    pub view_prefix: String,

    /// The view full-page components render in, unless they name their own layout.
    /// `LIVEWIRE_LAYOUT`.
    pub layout: String,

    /// Whether pages that render a component get Livewire's styles and script added before
    /// `</head>` and `</body>` when the page doesn't call `livewire_styles()` and
    /// `livewire_scripts()` itself. `LIVEWIRE_INJECT_ASSETS`.
    pub inject_assets: bool,

    /// Whether a component still renders when it redirects. `LIVEWIRE_RENDER_ON_REDIRECT`.
    pub render_on_redirect: bool,

    /// Whether `wire:navigate` shows a progress bar. `LIVEWIRE_NAVIGATE_PROGRESS_BAR`.
    pub navigate_progress_bar: bool,

    /// The progress bar's colour. `LIVEWIRE_NAVIGATE_PROGRESS_BAR_COLOR`.
    pub navigate_progress_bar_color: String,

    /// A token every snapshot carries. Change it when a release changes components in a way old
    /// pages can't follow: their next request then offers the user a reload.
    /// `LIVEWIRE_RELEASE_TOKEN`.
    pub release_token: String,

    /// The largest update request, in kilobytes. `LIVEWIRE_MAX_PAYLOAD_KILOBYTES`.
    pub max_payload_kilobytes: usize,

    /// The most components one update request may carry. `LIVEWIRE_MAX_COMPONENTS`.
    pub max_components: usize,

    /// The most property updates one component may receive in one request.
    /// `LIVEWIRE_MAX_UPDATES`.
    pub max_updates: usize,

    /// The most calls one component may receive in one request. `LIVEWIRE_MAX_CALLS`.
    pub max_calls: usize,

    /// The most route keys one list of models may take from the browser, as an action's
    /// argument. `LIVEWIRE_MAX_MODELS`.
    pub max_models: usize,

    /// The most models one update request may read by their keys, for its components' model
    /// properties and for the arguments of its calls. `LIVEWIRE_MAX_MODEL_LOOKUPS`.
    pub max_model_lookups: usize,

    /// The most components one request may mount, counting the children of children.
    /// `LIVEWIRE_MAX_MOUNTS`.
    pub max_mounts: usize,

    /// How large the files may be that one request's actions return for the browser to save,
    /// all of them together, in kilobytes. `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES`.
    pub max_download_kilobytes: usize,

    /// How many minutes a snapshot stays usable after the server made it, or `None` for the
    /// session's lifetime, `SESSION_LIFETIME`. Every response makes a new one, so only pages left
    /// alone for longer expire. `LIVEWIRE_SNAPSHOT_LIFETIME`.
    pub snapshot_lifetime_minutes: Option<u64>,
}

impl Default for LivewireConfig {
    fn default() -> Self {
        Self {
            update_uri: "/livewire/update".to_owned(),
            view_prefix: "livewire".to_owned(),
            layout: "layouts.app".to_owned(),
            inject_assets: true,
            render_on_redirect: false,
            navigate_progress_bar: true,
            navigate_progress_bar_color: "#2299dd".to_owned(),
            release_token: "a".to_owned(),
            max_payload_kilobytes: 1024,
            max_components: 50,
            max_updates: 250,
            max_calls: 50,
            max_models: 100,
            max_model_lookups: 1000,
            max_mounts: 1000,
            max_download_kilobytes: 10 * 1024,
            snapshot_lifetime_minutes: None,
        }
    }
}

impl LivewireConfig {
    /// Reads the configuration from the environment, with the defaults above for what isn't set.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let text = |key: &str, default: String| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or(default)
        };
        let flag = |key: &str, default: bool| env.get::<bool>(key).unwrap_or(default);
        let number = |key: &str, default: usize| {
            env.get::<usize>(key)
                .filter(|number| *number > 0)
                .unwrap_or(default)
        };

        let mut update_uri = text("LIVEWIRE_UPDATE_URI", defaults.update_uri);
        if !update_uri.starts_with('/') {
            update_uri.insert(0, '/');
        }

        Self {
            update_uri,
            view_prefix: env
                .get::<String>("LIVEWIRE_VIEW_PREFIX")
                .map_or(defaults.view_prefix, |prefix| {
                    prefix.trim().trim_matches('.').to_owned()
                }),
            layout: text("LIVEWIRE_LAYOUT", defaults.layout),
            inject_assets: flag("LIVEWIRE_INJECT_ASSETS", defaults.inject_assets),
            render_on_redirect: flag("LIVEWIRE_RENDER_ON_REDIRECT", defaults.render_on_redirect),
            navigate_progress_bar: flag(
                "LIVEWIRE_NAVIGATE_PROGRESS_BAR",
                defaults.navigate_progress_bar,
            ),
            navigate_progress_bar_color: text(
                "LIVEWIRE_NAVIGATE_PROGRESS_BAR_COLOR",
                defaults.navigate_progress_bar_color,
            ),
            release_token: text("LIVEWIRE_RELEASE_TOKEN", defaults.release_token),
            max_payload_kilobytes: number(
                "LIVEWIRE_MAX_PAYLOAD_KILOBYTES",
                defaults.max_payload_kilobytes,
            ),
            max_components: number("LIVEWIRE_MAX_COMPONENTS", defaults.max_components),
            max_updates: number("LIVEWIRE_MAX_UPDATES", defaults.max_updates),
            max_calls: number("LIVEWIRE_MAX_CALLS", defaults.max_calls),
            max_models: number("LIVEWIRE_MAX_MODELS", defaults.max_models),
            max_model_lookups: number("LIVEWIRE_MAX_MODEL_LOOKUPS", defaults.max_model_lookups),
            max_mounts: number("LIVEWIRE_MAX_MOUNTS", defaults.max_mounts),
            max_download_kilobytes: number(
                "LIVEWIRE_MAX_DOWNLOAD_KILOBYTES",
                defaults.max_download_kilobytes,
            ),
            snapshot_lifetime_minutes: env
                .get::<u64>("LIVEWIRE_SNAPSHOT_LIFETIME")
                .filter(|minutes| *minutes > 0),
        }
    }

    /// How long a snapshot stays usable: `snapshot_lifetime_minutes`, or the session's lifetime.
    pub(crate) fn snapshot_lifetime(&self) -> std::time::Duration {
        self.snapshot_lifetime_minutes.map_or_else(
            || *laravel::config().session.lifetime,
            |minutes| std::time::Duration::from_secs(minutes.saturating_mul(60)),
        )
    }

    /// The configuration of the current application, or the defaults when it has none.
    pub(crate) fn current() -> Self {
        laravel::config().get::<Self>().cloned().unwrap_or_default()
    }
}
