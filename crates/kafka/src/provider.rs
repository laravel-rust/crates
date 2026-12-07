//! The service provider.

use std::fmt;
use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::client::{Client, Definition, Handle};
use crate::config::KafkaConfig;
use crate::consumer::ConsumerBuilder;

/// Connects your application to Kafka.
///
/// Register it in `src/app.rs`, with the consumers `kafka:consume` can run:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_kafka::{ConsumedMessage, KafkaServiceProvider};
///
/// async fn handle_order(message: ConsumedMessage) -> laravel::Result<()> {
///     Ok(())
/// }
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(
///         KafkaServiceProvider::new()
///             .consumer("orders", |consumer| consumer.subscribe("orders").with_handler(handle_order)),
///     );
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Default)]
pub struct KafkaServiceProvider {
    consumers: Vec<(String, Definition)>,
}

impl fmt::Debug for KafkaServiceProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KafkaServiceProvider")
            .field(
                "consumers",
                &self
                    .consumers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl KafkaServiceProvider {
    /// The provider, without named consumers.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Name a consumer, for `kafka:consume --consumer=<name>`. `define` gets a builder from
    /// [`Kafka::consumer`](crate::Kafka::consumer) and returns it set up: topics, handler,
    /// group, dead letter queue. The command's options change what they name.
    #[must_use]
    pub fn consumer(
        mut self,
        name: impl Into<String>,
        define: impl Fn(ConsumerBuilder) -> ConsumerBuilder + Send + Sync + 'static,
    ) -> Self {
        self.consumers.push((name.into(), Arc::new(define)));
        self
    }
}

impl ServiceProvider for KafkaServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(KafkaConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let config = app.config();
        let client = Client::new(
            config.section::<KafkaConfig>().clone(),
            self.consumers.clone(),
        );
        config.section::<Handle>().set(client);
    }
}
