//! The service provider.

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use laravel::config::logging::LogLevel;
use laravel::container::Container;
use laravel::time::ToSpan;
use tracing_subscriber::EnvFilter;

use crate::config::ElasticsearchConfig;
use crate::logs::{self, Shipper};
use crate::manager::{Handle, Manager};

/// Connects your application to Elasticsearch.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_elasticsearch::ElasticsearchServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ElasticsearchServiceProvider::new());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Debug, Default)]
pub struct ElasticsearchServiceProvider(());

impl ElasticsearchServiceProvider {
    /// The provider.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl ServiceProvider for ElasticsearchServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let application = config.app.name.clone();
        let environment = config.app.env.to_string();

        config.set(ElasticsearchConfig::from_env(
            env,
            &application,
            &environment,
        ));
        config.set(Handle::default());
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config();
        let logs = &config.section::<ElasticsearchConfig>().logs;

        // A level that can't be read would write the application's own level without a
        // word. It is said here, by the setting's name.
        if let (true, Some(level)) = (logs.enabled, &logs.level)
            && let Err(error) = level.parse::<LogLevel>()
        {
            return Err(laravel::Error::msg(format!(
                "`ELASTICSEARCH_LOGS_LEVEL` is `{level}`: {error}"
            )));
        }

        // So would a connection for the log that doesn't exist: every line would wait for it,
        // and then be left out.
        if let (true, Some(name)) = (logs.enabled, &logs.connection)
            && !config
                .section::<ElasticsearchConfig>()
                .connections
                .contains_key(name)
        {
            return Err(laravel::Error::msg(format!(
                "`ELASTICSEARCH_LOGS_CONNECTION` is `{name}`: no Elasticsearch connection has that name"
            )));
        }

        Ok(())
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let (manager, logs) = {
            let config = app.config();
            let settings = config.section::<ElasticsearchConfig>().clone();
            let logs = settings.logs.clone();
            let manager = Manager::new(settings);

            config.section::<Handle>().set(manager.clone());
            (manager, logs)
        };

        app.instance(manager);

        // The application's log, written to Elasticsearch as well as to its own channels.
        if logs.enabled {
            let seconds = i64::try_from(logs.flush.as_secs().max(1)).unwrap_or(2);
            let shipper = Shipper::new(logs);

            let (lines, inner) = filters(app.config(), shipper.level());

            app.instance(shipper.clone());
            app.logging().layer(logs::layer(shipper, lines, inner));
            app.ticks()
                .every(seconds.seconds(), logs::flush_tick)
                .name("elasticsearch:logs");
            // Never due while the process runs: Laravel runs it once more as a server or
            // a worker stops, which is what it is for.
            app.ticks()
                .every(3650_i64.days(), logs::last_flush_tick)
                .name("elasticsearch:logs:last")
                .run_on_shutdown();
        }
    }
}

/// What is written to Elasticsearch, twice over: the level or the filter of
/// `ELASTICSEARCH_LOGS_LEVEL` when it is set and can be read, and the application's own
/// `LOG_LEVEL` otherwise. `boot` reports a setting that can't be read.
pub(crate) fn filters(config: &Config, level: Option<&str>) -> (EnvFilter, EnvFilter) {
    let level = level
        .and_then(|level| level.parse::<LogLevel>().ok())
        .unwrap_or_else(|| config.logging.level.clone());

    // A `LogLevel` has been read as a filter once already, so it reads as one here.
    (
        EnvFilter::new(level.as_str()),
        EnvFilter::new(level.as_str()),
    )
}
