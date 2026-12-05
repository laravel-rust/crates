//! Short URLs inside a booted application with a database: making them, visiting them,
//! what is recorded, and the settings.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::event::{self, Event};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel_short_url::{
    Error, ShortUrl, ShortUrlConfig, ShortUrlServiceProvider, ShortUrlVisit, ShortUrlVisited,
    Tracking, redirect, shorten,
};

const CHROME_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const SAFARI_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1";

/// A database file that no other test of this run uses.
///
/// Tests that share one SQLite file take turns at its write lock while their copies are
/// made, and now and then one waits too long. A file each means nobody waits.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/short-url-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ShortUrlServiceProvider);
        })
        .with_env("APP_URL", "https://example.com")
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .refresh_database()
}

fn create() -> Application {
    configure().create()
}

/// The text of the package's own error inside a framework error.
fn message(error: &laravel::Error) -> String {
    error.to_string()
}

#[laravel::test(app = create)]
async fn a_short_url_is_made_with_the_defaults(_app: Application) -> laravel::Result<()> {
    let before = laravel::now().timestamp();

    let short_url = shorten("https://destination.com/a/long/path?with=a&query=string#part")
        .make()
        .await?;

    assert_eq!(
        short_url.destination_url,
        "https://destination.com/a/long/path?with=a&query=string#part"
    );
    assert_eq!(short_url.url_key.len(), 5);
    assert!(
        short_url
            .url_key
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    );
    assert_eq!(
        short_url.default_short_url,
        format!("https://example.com/short/{}", short_url.url_key)
    );
    assert_eq!(short_url.redirect_status_code, 301);
    assert!(!short_url.single_use);
    assert!(!short_url.forward_query_params);
    assert_eq!(short_url.tracking(), Tracking::default());
    assert!(short_url.tracking_enabled());
    assert_eq!(
        short_url.tracking_fields(),
        [
            "ip_address",
            "operating_system",
            "operating_system_version",
            "browser",
            "browser_version",
            "referer_url",
            "device_type",
        ]
    );
    assert!(
        short_url
            .activated_at
            .is_some_and(|activated| activated >= before)
    );
    assert_eq!(short_url.deactivated_at, None);
    assert!(short_url.is_active());

    // It is in the database as it was returned.
    let stored = ShortUrl::find_or_fail(short_url.id).await?;
    assert_eq!(stored.url_key, short_url.url_key);
    assert_eq!(stored.destination_url, short_url.destination_url);
    assert_eq!(stored.redirect_status_code, 301);

    Ok(())
}

#[laravel::test(app = create)]
async fn generated_keys_differ(_app: Application) -> laravel::Result<()> {
    let mut keys = HashSet::new();

    for _ in 0..60 {
        keys.insert(shorten("https://destination.com").make().await?.url_key);
    }

    assert_eq!(keys.len(), 60);
    assert_eq!(ShortUrl::all().await?.len(), 60);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_key_of_your_own_must_be_usable_and_free(_app: Application) -> laravel::Result<()> {
    let short_url = shorten("https://destination.com")
        .url_key("custom-key")
        .make()
        .await?;

    assert_eq!(short_url.url_key, "custom-key");
    assert_eq!(
        short_url.default_short_url,
        "https://example.com/short/custom-key"
    );

    let error = shorten("https://elsewhere.com")
        .url_key("custom-key")
        .make()
        .await
        .unwrap_err();
    assert_eq!(
        message(&error),
        "A short URL with the key `custom-key` already exists."
    );

    for key in ["", "a/b", "two words", "..", "what?"] {
        let error = shorten("https://destination.com")
            .url_key(key)
            .make()
            .await
            .unwrap_err();
        assert_eq!(
            message(&error),
            Error::InvalidKey(key.to_owned()).to_string()
        );
    }

    assert_eq!(ShortUrl::all().await?.len(), 1);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_destination_must_start_with_an_allowed_scheme(_app: Application) -> laravel::Result<()> {
    for destination in [
        "destination.com",
        "ftp://destination.com",
        "javascript:alert(1)",
        "",
        "//destination.com",
    ] {
        let error = shorten(destination).make().await.unwrap_err();
        assert_eq!(
            message(&error),
            "The destination URL must begin with one of: http://, https://.",
            "{destination}"
        );
    }

    for destination in ["https://", "https:///path", "http://?x=1"] {
        let error = shorten(destination).make().await.unwrap_err();
        assert_eq!(
            message(&error),
            "The destination URL has no host.",
            "{destination}"
        );
    }

    // The scheme may be written in any case, and space around the address is dropped.
    let short_url = shorten("  HTTPS://Destination.com/Path  ").make().await?;
    assert_eq!(short_url.destination_url, "HTTPS://Destination.com/Path");

    Ok(())
}

#[laravel::test(app = create)]
async fn an_http_destination_becomes_https_unless_told_otherwise(
    _app: Application,
) -> laravel::Result<()> {
    let secure = shorten("http://destination.com/page?x=1").make().await?;
    assert_eq!(secure.destination_url, "https://destination.com/page?x=1");

    let insecure = shorten("http://destination.com/page")
        .secure(false)
        .make()
        .await?;
    assert_eq!(insecure.destination_url, "http://destination.com/page");

    let already = shorten("https://destination.com")
        .secure(true)
        .make()
        .await?;
    assert_eq!(already.destination_url, "https://destination.com");

    Ok(())
}

#[laravel::test(app = create)]
async fn only_redirect_statuses_are_accepted(app: Application) -> laravel::Result<()> {
    for status in [301, 302, 303, 307, 308] {
        let short_url = shorten("https://destination.com")
            .redirect_status_code(status)
            .make()
            .await?;

        app.get(format!("/short/{}", short_url.url_key))
            .await
            .assert_status(status)
            .assert_redirect_to("https://destination.com");
    }

    for status in [200, 300, 304, 404, 500] {
        let error = shorten("https://destination.com")
            .redirect_status_code(status)
            .make()
            .await
            .unwrap_err();
        assert_eq!(
            message(&error),
            format!("{status} isn't a redirect status. Use 301, 302, 303, 307 or 308.")
        );
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn activation_and_deactivation_times_must_make_sense(
    _app: Application,
) -> laravel::Result<()> {
    let now = laravel::now();

    let error = shorten("https://destination.com")
        .activate_at(&now - 1.minutes())
        .make()
        .await
        .unwrap_err();
    assert_eq!(
        message(&error),
        "The activation time must not be in the past."
    );

    let error = shorten("https://destination.com")
        .deactivate_at(&now - 1.minutes())
        .make()
        .await
        .unwrap_err();
    assert_eq!(
        message(&error),
        "The deactivation time must not be in the past."
    );

    let error = shorten("https://destination.com")
        .activate_at(&now + 2.days())
        .deactivate_at(&now + 1.days())
        .make()
        .await
        .unwrap_err();
    assert_eq!(
        message(&error),
        "The deactivation time must not be before the activation time."
    );

    let short_url = shorten("https://destination.com")
        .activate_at(&now + 1.days())
        .deactivate_at(&now + 2.days())
        .make()
        .await?;
    // The database keeps times to the microsecond, so they are compared by the second.
    let seconds =
        |moment: Option<laravel::time::Timestamp>| moment.map(|moment| moment.as_second());
    assert_eq!(
        seconds(short_url.activated_at),
        Some((&now + 1.days()).timestamp().as_second())
    );
    assert_eq!(
        seconds(short_url.deactivated_at),
        Some((&now + 2.days()).timestamp().as_second())
    );
    assert!(!short_url.is_active());

    Ok(())
}

#[laravel::test(app = create)]
async fn visiting_redirects_and_records_the_visitor(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let short_url = shorten("https://destination.com/page")
        .url_key("visit")
        .make()
        .await?;

    app.get("/short/visit")
        .header("user-agent", CHROME_WINDOWS)
        .from("https://news.example.org/story")
        .with_ip([203, 0, 113, 7])
        .await
        .assert_status(301)
        .assert_redirect_to("https://destination.com/page");

    let visits = short_url.visits().get().await?;
    assert_eq!(visits.len(), 1);

    let visit = &visits[0];
    assert_eq!(visit.short_url_id, short_url.id);
    assert_eq!(visit.ip_address.as_deref(), Some("203.0.113.7"));
    assert_eq!(visit.browser.as_deref(), Some("Chrome"));
    assert_eq!(visit.browser_version.as_deref(), Some("131.0.0.0"));
    assert_eq!(visit.operating_system.as_deref(), Some("Windows 10"));
    assert_eq!(visit.operating_system_version.as_deref(), Some("NT 10.0"));
    assert_eq!(visit.device_type.as_deref(), Some("desktop"));
    assert_eq!(
        visit.referer_url.as_deref(),
        Some("https://news.example.org/story")
    );
    assert!((laravel::now().timestamp().as_second() - visit.visited_at.as_second()).abs() < 60);

    events.assert_dispatched_times::<ShortUrlVisited>(1);
    events.assert_dispatched_where::<ShortUrlVisited>(|event| {
        event.short_url.id == short_url.id && event.visit.id == visit.id
    });

    // A second visit, from a phone, without a referer.
    app.get("/short/visit")
        .header("user-agent", SAFARI_IPHONE)
        .await
        .assert_redirect_to("https://destination.com/page");

    let visits = short_url.visits().order_by(ShortUrlVisit::id).get().await?;
    assert_eq!(visits.len(), 2);
    assert_eq!(visits[1].browser.as_deref(), Some("Safari"));
    assert_eq!(visits[1].operating_system.as_deref(), Some("iPhone"));
    assert_eq!(visits[1].device_type.as_deref(), Some("mobile"));
    assert_eq!(visits[1].referer_url, None);

    Ok(())
}

#[laravel::test(app = create)]
async fn without_tracking_a_visit_is_stored_with_its_time_alone(
    app: Application,
) -> laravel::Result<()> {
    let untracked = shorten("https://destination.com")
        .url_key("quiet")
        .track_visits(false)
        .make()
        .await?;
    assert!(!untracked.tracking_enabled());

    app.get("/short/quiet")
        .header("user-agent", CHROME_WINDOWS)
        .from("https://news.example.org/story")
        .with_ip([203, 0, 113, 7])
        .await
        .assert_redirect_to("https://destination.com");

    let visit = untracked
        .visits()
        .first()
        .await?
        .expect("the visit is still counted");
    assert_eq!(visit.ip_address, None);
    assert_eq!(visit.browser, None);
    assert_eq!(visit.browser_version, None);
    assert_eq!(visit.operating_system, None);
    assert_eq!(visit.operating_system_version, None);
    assert_eq!(visit.device_type, None);
    assert_eq!(visit.referer_url, None);

    // Each field can be left out on its own.
    let partial = shorten("https://destination.com")
        .url_key("partial")
        .track_ip_address(false)
        .track_referer_url(false)
        .track_browser_version(false)
        .track_operating_system_version(false)
        .make()
        .await?;
    assert_eq!(
        partial.tracking_fields(),
        ["operating_system", "browser", "device_type"]
    );

    app.get("/short/partial")
        .header("user-agent", CHROME_WINDOWS)
        .from("https://news.example.org/story")
        .with_ip([203, 0, 113, 7])
        .await
        .assert_redirect();

    let visit = partial.visits().first().await?.expect("a visit");
    assert_eq!(visit.ip_address, None);
    assert_eq!(visit.referer_url, None);
    assert_eq!(visit.browser.as_deref(), Some("Chrome"));
    assert_eq!(visit.browser_version, None);
    assert_eq!(visit.operating_system.as_deref(), Some("Windows 10"));
    assert_eq!(visit.operating_system_version, None);
    assert_eq!(visit.device_type.as_deref(), Some("desktop"));

    let only = shorten("https://destination.com")
        .url_key("only-device")
        .track_ip_address(false)
        .track_referer_url(false)
        .track_browser(false)
        .track_browser_version(false)
        .track_operating_system(false)
        .track_operating_system_version(false)
        .make()
        .await?;
    assert_eq!(only.tracking_fields(), ["device_type"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_single_use_short_url_works_once(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let short_url = shorten("https://destination.com")
        .url_key("once")
        .single_use()
        .make()
        .await?;
    assert!(short_url.single_use);

    app.get("/short/once")
        .await
        .assert_redirect_to("https://destination.com");
    app.get("/short/once").await.assert_not_found();
    app.get("/short/once").await.assert_not_found();

    assert_eq!(short_url.visits().count().await?, 1);
    events.assert_dispatched_times::<ShortUrlVisited>(1);

    // It also works once when tracking is off: the visit itself is what is counted.
    shorten("https://destination.com")
        .url_key("once-quiet")
        .single_use()
        .track_visits(false)
        .make()
        .await?;

    app.get("/short/once-quiet").await.assert_redirect();
    app.get("/short/once-quiet").await.assert_not_found();

    Ok(())
}

#[laravel::test(app = create)]
async fn a_short_url_only_works_between_its_times(app: Application) -> laravel::Result<()> {
    let now = laravel::now();

    let campaign = shorten("https://destination.com/sale")
        .url_key("sale")
        .activate_at(&now + 1.days())
        .deactivate_at(&now + 3.days())
        .make()
        .await?;

    app.get("/short/sale").await.assert_not_found();
    assert_eq!(campaign.visits().count().await?, 0);

    app.travel(2.days());
    assert!(campaign.is_active());
    app.get("/short/sale")
        .await
        .assert_redirect_to("https://destination.com/sale");

    app.travel(2.days());
    assert!(!campaign.is_active());
    app.get("/short/sale").await.assert_not_found();

    assert_eq!(campaign.visits().count().await?, 1);

    Ok(())
}

#[laravel::test(app = create)]
async fn an_unknown_key_is_not_found(app: Application) {
    app.get("/short/nothing").await.assert_not_found();
    app.get("/short/").await.assert_not_found();
    app.get("/short").await.assert_not_found();
}

#[laravel::test(app = create)]
async fn the_query_string_is_forwarded_when_asked(app: Application) -> laravel::Result<()> {
    shorten("https://destination.com/page")
        .url_key("plain")
        .make()
        .await?;
    shorten("https://destination.com/page")
        .url_key("forward")
        .forward_query_params(true)
        .make()
        .await?;
    shorten("https://destination.com/page?fixed=1#top")
        .url_key("forward-more")
        .forward_query_params(true)
        .make()
        .await?;

    // Not forwarded unless asked.
    app.get("/short/plain?utm_source=mail")
        .await
        .assert_redirect_to("https://destination.com/page");

    app.get("/short/forward?utm_source=mail&utm_campaign=spring%20sale")
        .await
        .assert_redirect_to(
            "https://destination.com/page?utm_source=mail&utm_campaign=spring%20sale",
        );

    app.get("/short/forward")
        .await
        .assert_redirect_to("https://destination.com/page");

    // The destination's own query and fragment stay where they belong.
    app.get("/short/forward-more?a=b")
        .await
        .assert_redirect_to("https://destination.com/page?fixed=1&a=b#top");

    Ok(())
}

#[laravel::test]
async fn the_environment_sets_the_defaults_for_new_short_urls() -> laravel::Result<()> {
    let app = configure()
        .with_env("SHORT_URL_PREFIX", "s")
        .with_env("SHORT_URL_DEFAULT_URL", "https://exm.pl/")
        .with_env("SHORT_URL_KEY_LENGTH", "8")
        .with_env("SHORT_URL_ALPHABET", "abcdefghjkmnpqrstuvwxyz23456789")
        .with_env("SHORT_URL_FORWARD_QUERY_PARAMS", "true")
        .with_env("SHORT_URL_ENFORCE_HTTPS", "false")
        .with_env("SHORT_URL_TRACK_IP_ADDRESS", "false")
        .with_env("SHORT_URL_TRACK_REFERER_URL", "false")
        .create();

    app.scope(async || {
        let short_url = shorten("http://destination.com").make().await.unwrap();

        assert_eq!(short_url.url_key.len(), 8);
        assert!(
            short_url
                .url_key
                .chars()
                .all(|character| "abcdefghjkmnpqrstuvwxyz23456789".contains(character)),
            "{}",
            short_url.url_key
        );
        assert_eq!(
            short_url.default_short_url,
            format!("https://exm.pl/s/{}", short_url.url_key)
        );
        assert_eq!(short_url.destination_url, "http://destination.com");
        assert!(short_url.forward_query_params);
        assert_eq!(
            short_url.tracking_fields(),
            [
                "operating_system",
                "operating_system_version",
                "browser",
                "browser_version",
                "device_type",
            ]
        );

        // What the builder says wins over the environment.
        let other = shorten("http://destination.com")
            .secure(true)
            .forward_query_params(false)
            .track_ip_address(true)
            .make()
            .await
            .unwrap();
        assert_eq!(other.destination_url, "https://destination.com");
        assert!(!other.forward_query_params);
        assert!(other.track_ip_address);
    })
    .await;

    // The route moved with the prefix.
    let key = app
        .scope(async || {
            shorten("https://destination.com")
                .url_key("moved")
                .make()
                .await
                .unwrap()
                .url_key
        })
        .await;
    app.get(format!("/s/{key}?x=1"))
        .await
        .assert_redirect_to("https://destination.com?x=1");
    app.get(format!("/short/{key}")).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn tracking_can_be_off_by_default() -> laravel::Result<()> {
    let app = configure()
        .with_env("SHORT_URL_TRACK_VISITS", "false")
        .create();

    app.scope(async || {
        let quiet = shorten("https://destination.com").make().await.unwrap();
        assert!(!quiet.tracking_enabled());

        let tracked = shorten("https://destination.com")
            .track_visits(true)
            .make()
            .await
            .unwrap();
        assert!(tracked.tracking_enabled());
    })
    .await;

    Ok(())
}

#[laravel::test]
async fn short_urls_can_live_at_the_root() -> laravel::Result<()> {
    // An empty variable counts as unset, so a lone slash is how the prefix is removed.
    let app = configure().with_env("SHORT_URL_PREFIX", "/").create();

    let short_url = app
        .scope(async || {
            shorten("https://destination.com")
                .url_key("root")
                .make()
                .await
                .unwrap()
        })
        .await;

    assert_eq!(short_url.default_short_url, "https://example.com/root");
    app.get("/root")
        .await
        .assert_redirect_to("https://destination.com");
    app.get("/short/root").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_application_can_serve_short_urls_on_its_own_route() -> laravel::Result<()> {
    let app = configure()
        .with_env("SHORT_URL_DEFAULT_ROUTE", "false")
        .with_config(|config, _| {
            config.section_mut::<ShortUrlConfig>().prefix = "/go".to_owned();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/go/{key}", redirect);
            });
        })
        .create();

    let short_url = app
        .scope(async || {
            shorten("https://destination.com")
                .url_key("mine")
                .make()
                .await
                .unwrap()
        })
        .await;

    assert_eq!(short_url.default_short_url, "https://example.com/go/mine");
    app.get("/go/mine")
        .await
        .assert_redirect_to("https://destination.com");
    app.get("/short/mine").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_handler_of_your_own_can_decide_before_the_visit() -> laravel::Result<()> {
    use laravel::prelude::*;

    async fn members_only(
        Params(key): Params<String>,
        request: Request,
    ) -> laravel::Result<Redirect> {
        if request.header("x-member").is_none() {
            return Ok(Redirect::to("/join"));
        }

        let short_url = ShortUrl::find_by_key(&key).await?.or_abort(404)?;

        short_url.visit(&request).await
    }

    let app = configure()
        .with_env("SHORT_URL_DEFAULT_ROUTE", "false")
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/m/{key}", members_only);
            });
        })
        .create();

    let short_url = app
        .scope(async || {
            shorten("https://destination.com")
                .url_key("club")
                .make()
                .await
                .unwrap()
        })
        .await;

    app.get("/m/club").await.assert_status(302);
    app.get("/m/club")
        .header("x-member", "yes")
        .await
        .assert_status(301)
        .assert_redirect_to("https://destination.com");
    app.get("/m/unknown")
        .header("x-member", "yes")
        .await
        .assert_not_found();

    let visits = app
        .scope(async || short_url.visits().count().await.unwrap())
        .await;
    assert_eq!(visits, 1);

    Ok(())
}

#[laravel::test]
async fn settings_that_cant_work_stop_the_application_from_booting() {
    for (variable, value) in [
        ("SHORT_URL_PREFIX", "/has space"),
        ("SHORT_URL_PREFIX", "/{key}"),
        ("SHORT_URL_DEFAULT_URL", "exm.pl"),
        ("SHORT_URL_KEY_LENGTH", "2"),
        ("SHORT_URL_ALPHABET", "abc"),
        ("SHORT_URL_ALPHABET", "abcdefghijklmnopa"),
    ] {
        let app = configure().with_env(variable, value).create();
        let error = app.boot().await.unwrap_err().to_string();

        assert!(
            error.contains(&format!("The short URL setting `{variable}` is invalid:")),
            "{variable}={value}: {error}"
        );
    }
}

#[laravel::test(app = create)]
async fn short_urls_are_found_by_key_and_by_destination(_app: Application) -> laravel::Result<()> {
    let first = shorten("https://destination.com")
        .url_key("first")
        .make()
        .await?;
    let second = shorten("https://destination.com")
        .url_key("second")
        .make()
        .await?;
    shorten("https://elsewhere.com")
        .url_key("third")
        .make()
        .await?;

    assert_eq!(
        ShortUrl::find_by_key("second").await?.map(|found| found.id),
        Some(second.id)
    );
    assert!(ShortUrl::find_by_key("missing").await?.is_none());
    // Keys are compared exactly.
    assert!(ShortUrl::find_by_key("First").await?.is_none());

    let found = ShortUrl::find_by_destination_url("https://destination.com").await?;
    assert_eq!(
        found
            .iter()
            .map(|short_url| short_url.id)
            .collect::<Vec<_>>(),
        [first.id, second.id]
    );
    assert!(
        ShortUrl::find_by_destination_url("https://nowhere.com")
            .await?
            .is_empty()
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn deleting_a_short_url_deletes_its_visits(app: Application) -> laravel::Result<()> {
    let short_url = shorten("https://destination.com")
        .url_key("gone")
        .make()
        .await?;

    app.get("/short/gone").await.assert_redirect();
    app.get("/short/gone").await.assert_redirect();
    assert_eq!(ShortUrlVisit::all().await?.len(), 2);

    short_url.delete().await?;

    assert_eq!(ShortUrlVisit::all().await?.len(), 0);
    app.get("/short/gone").await.assert_not_found();

    Ok(())
}

static HEARD: AtomicUsize = AtomicUsize::new(0);

#[laravel::test]
async fn a_listener_that_fails_doesnt_stop_the_visitor() -> laravel::Result<()> {
    let app = configure()
        .with_events(|events, _config| {
            events.listen(
                async |event: Event<ShortUrlVisited>| -> laravel::Result<()> {
                    HEARD.fetch_add(1, Ordering::SeqCst);

                    Err(laravel::Error::msg(format!(
                        "couldn't count {}",
                        event.short_url.url_key
                    )))
                },
            );
        })
        .create();

    app.scope(async || {
        shorten("https://destination.com")
            .url_key("heard")
            .make()
            .await
            .unwrap();
    })
    .await;

    app.get("/short/heard")
        .await
        .assert_redirect_to("https://destination.com");
    assert_eq!(HEARD.load(Ordering::SeqCst), 1);

    Ok(())
}

#[laravel::test]
async fn making_a_short_url_needs_the_provider() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();

    app.scope(async || {
        let error = shorten("https://destination.com").make().await.unwrap_err();

        assert_eq!(
            message(&error),
            "The short URL configuration isn't loaded. Add `ShortUrlServiceProvider` in `with_providers`."
        );
    })
    .await;
}
