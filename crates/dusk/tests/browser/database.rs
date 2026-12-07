//! The test's database and the browser's requests are the same: `refresh_database` gives each
//! test its own transaction, and the application Dusk serves runs inside it.

use laravel::db;
use laravel::testing::prelude::*;
use laravel_dusk::prelude::*;

use crate::app::create;

#[laravel::test(app = create)]
async fn the_browser_and_the_test_see_each_others_rows(app: Application) -> laravel::Result<()> {
    db::query!("insert into notes (body) values ('Written by the test')")
        .insert()
        .await?;
    let browser = app.browser().await;

    browser
        .visit("/notes")
        .assert_see("Written by the test")
        .type_("body", "Written in the browser")
        .press("Add note")
        .assert_path_is("/notes")
        .assert_see("Written in the browser")
        .await;

    app.assert_database_has("notes", json!({ "body": "Written in the browser" }))
        .await;
    app.assert_database_count("notes", 2).await;

    Ok(())
}

#[laravel::test(app = create)]
async fn every_test_starts_with_the_migrated_database(app: Application) {
    let browser = app.browser().await;

    browser
        .visit("/notes")
        .assert_count("[dusk=notes] li", 0)
        .await;
    app.assert_database_empty("notes").await;
}
