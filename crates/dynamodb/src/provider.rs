use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::client::{DynamoDb, Handle};
use crate::config::DynamoDbConfig;

/// Connects your application to DynamoDB.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_dynamodb::DynamoDbServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(DynamoDbServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// It reads [`DynamoDbConfig`] from the environment, makes the application's [`DynamoDb`]
/// connections, which models find by themselves, and adds the `dynamodb:migrate` and
/// `dynamodb:tables` commands.
#[derive(Debug, Clone, Copy, Default)]
pub struct DynamoDbServiceProvider;

impl ServiceProvider for DynamoDbServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(DynamoDbConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let dynamodb = {
            let config = app.config();
            let dynamodb = DynamoDb::new(config.section::<DynamoDbConfig>().clone());
            config.section::<Handle>().set(dynamodb.clone());
            dynamodb
        };
        app.instance(dynamodb);
    }
}
