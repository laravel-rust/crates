//! `src/Features/SupportReleaseTokens/UnitTest.php`.
//!
//! PHP's `memo.release` joins three tokens: Livewire's own, the application's
//! (`livewire.release_token`) and the component's (`releaseToken()`). The crate has the
//! application's, `LIVEWIRE_RELEASE_TOKEN` (README, "All variables"), so PHP's `foo-bar-baz` is
//! `bar` here, and PHP's test of Livewire's own token is a GAP (matrix). The application's token
//! changes between two applications: they keep the session in its cookie, so that the token is
//! all that differs. PHP calls `Checksum::verify` itself in the last two tests; the ports send
//! the snapshots to `/livewire/update`, where a refusal is a `419`, as PHP's
//! `LivewireReleaseTokenMismatchException` is.

use laravel::Application;
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde_json::{Value, json};

use crate::{base, sign, update};

fn release(token: &str) -> Application {
    base()
        .with_env("LIVEWIRE_RELEASE_TOKEN", token)
        .with_env("SESSION_DRIVER", "cookie")
        .create()
}

fn bar() -> Application {
    release("bar")
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithReleaseToken {}

#[component(name = "conformance.release.component")]
impl ComponentWithReleaseToken {}

fn snapshot(component: &Testable<ComponentWithReleaseToken>) -> Value {
    serde_json::from_str(component.snapshot().unwrap()).unwrap()
}

/// Posts `snapshot` to `app` with no updates and no calls, in the session of `component`.
async fn post(
    app: &Application,
    component: &Testable<ComponentWithReleaseToken>,
    snapshot: &Value,
) -> u16 {
    update(
        app,
        component.response().unwrap(),
        vec![crate::component(
            &snapshot.to_string(),
            json!({}),
            json!([]),
        )],
    )
    .await
    .status()
    .as_u16()
}

#[laravel::test(app = bar)]
async fn test_release_token_is_added_to_the_snapshot(app: Application) {
    let component = Livewire::test::<ComponentWithReleaseToken>(&app).await;
    assert_eq!(snapshot(&component)["memo"]["release"], "bar");
}

#[laravel::test(app = bar)]
async fn test_release_token_is_checked_on_subsequent_requests_and_passes_if_the_release_token_matches(
    app: Application,
) {
    let mut component = Livewire::test::<ComponentWithReleaseToken>(&app).await;
    component.refresh().await.assert_ok();

    // Another application with the same token takes the state too: the session is in its cookie.
    let same = release("bar");
    assert_eq!(post(&same, &component, &snapshot(&component)).await, 200);
}

#[laravel::test(app = bar)]
async fn test_release_token_is_checked_on_subsequent_requests_and_fails_if_the_application_release_token_does_not_match(
    app: Application,
) {
    let component = Livewire::test::<ComponentWithReleaseToken>(&app).await;
    let bob = release("bob");
    assert_eq!(post(&bob, &component, &snapshot(&component)).await, 419);
}

/// A snapshot from before release tokens: no `memo.release`, and `memo.children` in its
/// checksum. PHP checks the release first, so that the page gets the release's error, which
/// asks for a reload, and not the checksum's. The crate refuses both with a `419`, which
/// livewire.js answers with the same reload prompt. PHP's children are `{id, tag}` objects
/// in this test; Livewire's, and the crate's, are `[tag, id]`.
#[laravel::test(app = bar)]
async fn test_release_token_is_verified_before_checksum_so_old_snapshots_get_proper_error(
    app: Application,
) {
    let component = Livewire::test::<ComponentWithReleaseToken>(&app).await;
    let mut old = snapshot(&component);
    old["memo"].as_object_mut().unwrap().remove("release");
    old["memo"]["children"] = json!({"child-1": ["div", "child-1"]});

    // With a checksum that the server no longer computes the same way: here the one the
    // snapshot had before its release was taken out...
    assert_eq!(post(&app, &component, &old).await, 419);

    // ...and signed as the server signs today, where only the release is missing.
    let mut signed = old.clone();
    signed["checksum"] = json!(sign(&old["data"], &old["memo"]));
    assert_eq!(post(&app, &component, &signed).await, 419);
}

#[laravel::test(app = bar)]
async fn test_unknown_component_in_snapshot_is_treated_as_release_token_mismatch(app: Application) {
    let component = Livewire::test::<ComponentWithReleaseToken>(&app).await;

    // PHP's snapshot, with an empty object for PHP's empty array of data.
    let unknown = json!({
        "memo": {"name": "page.component", "id": "test-id"},
        "data": {},
        "checksum": "0".repeat(64),
    });
    assert_eq!(post(&app, &component, &unknown).await, 419);

    // The same name in a snapshot that is signed, of this session and release: still a `419`.
    let mut renamed = snapshot(&component);
    renamed["memo"]["name"] = json!("page.component");
    renamed["checksum"] = json!(sign(&renamed["data"], &renamed["memo"]));
    assert_eq!(post(&app, &component, &renamed).await, 419);

    // The signature is right: signed again under its own name, the snapshot goes through.
    let mut original = snapshot(&component);
    original["checksum"] = json!(sign(&original["data"], &original["memo"]));
    assert_eq!(post(&app, &component, &original).await, 200);
}
