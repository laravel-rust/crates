use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::client::{Handle, Sheets};
use crate::config::SheetsConfig;
use crate::credentials;

/// Connects your application to Google Sheets.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_google_sheets_api::SheetsServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(SheetsServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// The provider reads the `GOOGLE_*` variables, binds the [`Sheets`] client, and checks the
/// configuration and the service account's key when the application starts.
#[derive(Debug, Clone, Copy, Default)]
pub struct SheetsServiceProvider;

impl ServiceProvider for SheetsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(SheetsConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        let config = app.config().section::<SheetsConfig>().clone();
        let client = Sheets::new(config);

        app.config().section::<Handle>().set(client.clone());
        app.instance(client);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config().section::<SheetsConfig>();
        config.validate()?;

        // A relative key path is taken from the application's directory, which `check` finds
        // through the context; boot has none, so the path is resolved here.
        let mut checked = config.clone();
        if let Some(location) = checked.service_account.as_mut()
            && !location.trim_start().starts_with('{')
            && std::path::Path::new(location.trim()).is_relative()
        {
            *location = app
                .config()
                .app
                .base_path
                .join(location.trim())
                .display()
                .to_string();
        }
        credentials::check(&checked)?;

        Ok(())
    }
}
