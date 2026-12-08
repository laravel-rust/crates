use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_livewire::LivewireServiceProvider;

use crate::routes;

// The skeleton's application, without what the benchmark doesn't use: no Inertia or Vite middleware (the PHP
// skeleton has neither), and no users, login or migrations, since the database comes ready from
// scripts/make_db.py. The `web` group keeps the framework's defaults: cookies, session and CSRF.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
}

pub fn create() -> Application {
    configure().create()
}
