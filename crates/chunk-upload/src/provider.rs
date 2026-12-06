use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::ChunkUploadConfig;
use crate::storage::Store;

/// Reads the `CHUNK_UPLOAD_*` settings, adds the `uploads:clear` command, and has the
/// scheduler run it.
///
/// It also checks, when the application starts, that the chunks have a local disk to wait on.
/// A `CHUNK_UPLOAD_DISK` that isn't one stops the application with an error that says so,
/// rather than failing the first upload.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_chunk_upload::ChunkUploadServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ChunkUploadServiceProvider);
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct ChunkUploadServiceProvider;

impl ServiceProvider for ChunkUploadServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(ChunkUploadConfig::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let schedule = app.config().section::<ChunkUploadConfig>().schedule.clone();

        if schedule.enabled {
            app.schedule()
                .call(crate::command::scheduled)
                .cron(&schedule.cron)
                .name("uploads:clear");
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config();

        Store::resolve(config.section::<ChunkUploadConfig>(), config)?;

        Ok(())
    }
}
