//! `truncate_database`, for an application whose tests don't refresh the database: the rows
//! the browser and the test wrote are committed, and truncation takes them away.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::db;
use laravel::testing::prelude::*;
use laravel::view::Html;
use laravel_dusk::prelude::*;

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// Counts the rows of `notes` and `users`, as the browser sees them.
pub async fn notes() -> laravel::Result<Html> {
    let count: i64 = db::query!("select count(*) from notes")
        .scalar()
        .await?
        .unwrap_or_default();
    let users: i64 = db::query!("select count(*) from users")
        .scalar()
        .await?
        .unwrap_or_default();
    Ok(Html::raw(format!(
        "<!doctype html><title>Notes</title><p dusk=\"notes\">{count} notes</p><p dusk=\"users\">{users} users</p>"
    )))
}

fn create() -> Application {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let database = format!(
        "sqlite://{}/dusk-truncation-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );

    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database)
        .with_env("DUSK_PORT", "8880-8889")
        .with_providers(|providers| {
            providers.add(DuskServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/notes", notes);
            });
        })
        .create()
}

#[laravel::test(app = create)]
async fn truncation_empties_the_tables_but_the_ones_kept(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    db::query!("insert into notes (body) values ('First'), ('Second')")
        .insert()
        .await?;
    db::query!(
        "insert into users (name, email, password, created_at, updated_at) values ('Taylor', 'taylor@laravel.com', 'x', '2026-12-07', '2026-12-07')"
    )
    .insert()
    .await?;

    let browser = app.browser().await;
    browser
        .visit("/notes")
        .assert_see_in("@notes", "2 notes")
        .assert_see_in("@users", "1 users")
        .await;

    laravel_dusk::truncate_database(&["users"]).await?;

    browser
        .refresh()
        .assert_see_in("@notes", "0 notes")
        .assert_see_in("@users", "1 users")
        .await;
    let migrated: i64 = db::query!("select count(*) from migrations")
        .scalar()
        .await?
        .unwrap_or_default();
    assert_eq!(migrated, 2);

    Ok(())
}
