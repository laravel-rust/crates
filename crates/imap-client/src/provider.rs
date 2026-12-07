//! The service provider.

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::config::ImapConfig;
use crate::manager::{Handle, Imap};

/// Connects your application to its mailboxes.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_imap_client::ImapServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ImapServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// It reads the `IMAP_*` variables into [`ImapConfig`], binds the [`Imap`] accounts in the
/// container, and adds the `imap:idle` command. Nothing connects until it is used.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImapServiceProvider;

impl ServiceProvider for ImapServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(ImapConfig::from_env(env));
        config.set(Handle::default());
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let imap = {
            let config = app.config();
            let imap = Imap::new(config.section::<ImapConfig>().clone());
            config.section::<Handle>().set(imap.clone());
            imap
        };
        imap.remember();

        app.instance(imap);
    }
}
