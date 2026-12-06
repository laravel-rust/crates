//! The banner inside a booted application: when it shows, what answering does, the cookie,
//! the shared view data and the settings.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::event::{self, Event};
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Next, Request, Response, middleware};
use laravel::testing::prelude::*;
use laravel_cookie_consent::{
    Consent, ConsentAnswered, CookieConsentConfig, CookieConsentServiceProvider, consent,
};

const COOKIE: &str = "laravel_cookie_consent";

async fn status(request: Request) -> String {
    let answer = consent(&request);

    format!(
        "{} agreed={} answered={}",
        answer.as_str(),
        answer.is_agreed(),
        answer.is_answered()
    )
}

fn configure_in(directory: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(directory)
        .with_providers(|providers| {
            providers.add(CookieConsentServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.view("/", "home");
                route.get("/status", status);
            });
        })
}

fn configure() -> ApplicationBuilder {
    configure_in(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
}

fn create() -> Application {
    configure().create()
}

#[laravel::test(app = create)]
async fn a_new_visitor_sees_the_banner(app: Application) {
    let page = app.get("/").await;

    page.assert_ok()
        .assert_see("<h1>Home</h1>")
        .assert_see("js-cookie-consent")
        .assert_see("This site uses cookies to remember your preferences and to see how it is used.")
        .assert_see(r#"data-cookie-name="laravel_cookie_consent""#)
        .assert_see(r#"<form class="js-cookie-consent-form cookie-consent__actions" method="post" action="/cookie-consent">"#)
        .assert_see(r#"name="_token""#)
        .assert_see(r#"<button type="submit" name="answer" value="agree" class="js-cookie-consent-agree cookie-consent__agree">Allow cookies</button>"#)
        .assert_see("<style>")
        .assert_see("<script>")
        .assert_see("analytics off")
        .assert_see("answer=unanswered answered=false refused=false enabled=true");

    // No button to decline and no link unless they are asked for.
    page.assert_dont_see("js-cookie-consent-refuse")
        .assert_dont_see("cookie-consent__policy\" href");

    // The banner sits at the end of the body, where the layout includes it.
    let html = page.text();
    assert!(html.find("</main>").unwrap() < html.find("js-cookie-consent").unwrap());
    assert!(html.find("</script>").unwrap() < html.find("</body>").unwrap());
}

#[laravel::test(app = create)]
async fn agreeing_stores_the_answer_and_hides_the_banner(app: Application) {
    let events = event::fake();

    let answered = app
        .post("/cookie-consent")
        .from("/")
        .form([("answer", "agree")])
        .await;

    answered.assert_redirect().assert_cookie(COOKIE, "1");

    let cookie = answered
        .header("set-cookie")
        .expect("the response sets the consent cookie")
        .to_owned();
    assert!(cookie.contains("Max-Age=31536000"), "{cookie}");
    assert!(cookie.contains("Path=/"), "{cookie}");
    assert!(
        !cookie.to_ascii_lowercase().contains("httponly"),
        "{cookie}"
    );

    events.assert_dispatched_where::<ConsentAnswered>(|event| {
        event.consent == Consent::Agreed && event.previous == Consent::Unanswered
    });

    let page = app.get("/").cookie(COOKIE, "1").await;
    page.assert_ok()
        .assert_see("<h1>Home</h1>")
        .assert_see("analytics on")
        .assert_see("answer=agreed answered=true refused=false enabled=true")
        .assert_dont_see("js-cookie-consent")
        .assert_dont_see("<script>");

    app.get("/status")
        .cookie(COOKIE, "1")
        .await
        .assert_see("agreed agreed=true answered=true");
}

#[laravel::test(app = create)]
async fn a_plain_form_is_sent_back_to_the_page_it_came_from(app: Application) {
    // The button's own field is the only one a form without JavaScript sends.
    app.post("/cookie-consent")
        .from("/pricing")
        .form([("answer", "agree")])
        .await
        .assert_redirect_to("/pricing")
        .assert_cookie(COOKIE, "1");

    // With no field at all the visitor agrees, which is what the one-button banner means.
    app.post("/cookie-consent")
        .from("/")
        .await
        .assert_redirect()
        .assert_cookie(COOKIE, "1");
}

#[laravel::test(app = create)]
async fn a_script_gets_json_back(app: Application) {
    app.post("/cookie-consent")
        .header("accept", "application/json")
        .form([("answer", "agree")])
        .await
        .assert_ok()
        .assert_json(serde_json::json!({ "consent": "agreed" }))
        .assert_cookie(COOKIE, "1");

    app.post("/cookie-consent")
        .header("accept", "application/json")
        .form([("answer", "refuse")])
        .await
        .assert_ok()
        .assert_json(serde_json::json!({ "consent": "refused" }))
        .assert_cookie(COOKIE, "0");
}

#[laravel::test(app = create)]
async fn refusing_is_an_answer_too(app: Application) {
    let events = event::fake();

    app.post("/cookie-consent")
        .from("/")
        .form([("answer", "refuse")])
        .await
        .assert_redirect()
        .assert_cookie(COOKIE, "0");

    events.assert_dispatched_where::<ConsentAnswered>(|event| event.consent == Consent::Refused);

    // The banner is gone, and nothing that needs consent is switched on.
    app.get("/")
        .cookie(COOKIE, "0")
        .await
        .assert_see("analytics off")
        .assert_see("answer=refused answered=true refused=true")
        .assert_dont_see("js-cookie-consent");

    app.get("/status")
        .cookie(COOKIE, "0")
        .await
        .assert_see("refused agreed=false answered=true");
}

#[laravel::test(app = create)]
async fn an_answer_can_be_taken_back(app: Application) {
    let events = event::fake();

    app.post("/cookie-consent")
        .from("/")
        .cookie(COOKIE, "1")
        .form([("answer", "reset")])
        .await
        .assert_redirect()
        .assert_cookie_expired(COOKIE);

    events.assert_dispatched_where::<ConsentAnswered>(|event| {
        event.consent == Consent::Unanswered && event.previous == Consent::Agreed
    });

    // Without the cookie the visitor is asked again.
    app.get("/").await.assert_see("js-cookie-consent");
}

#[laravel::test(app = create)]
async fn an_answer_that_isnt_one_is_refused(app: Application) {
    app.post("/cookie-consent")
        .form([("answer", "maybe")])
        .await
        .assert_status(422)
        .assert_cookie_missing(COOKIE);

    // The route only takes answers. Nothing is stored by looking at it.
    app.get("/cookie-consent").await.assert_status(405);
}

#[laravel::test(app = create)]
async fn a_cookie_with_another_value_counts_as_no_answer(app: Application) {
    for value in ["yes", "2", "true", ""] {
        app.get("/status")
            .cookie(COOKIE, value)
            .await
            .assert_see("unanswered agreed=false answered=false");

        app.get("/")
            .cookie(COOKIE, value)
            .await
            .assert_see("js-cookie-consent");
    }

    // Other cookies don't count.
    app.get("/status")
        .cookie("cookie_consent", "1")
        .await
        .assert_see("unanswered");
}

#[laravel::test]
async fn the_banner_can_offer_to_decline_and_link_to_a_policy() {
    let app = configure()
        .with_env("COOKIE_CONSENT_REFUSE_BUTTON", "true")
        .with_env("COOKIE_CONSENT_REFUSE", "No, thanks")
        .with_env("COOKIE_CONSENT_AGREE", "Yes, that's fine")
        .with_env(
            "COOKIE_CONSENT_MESSAGE",
            "We'd like to use <b>cookies</b> & similar.",
        )
        .with_env(
            "COOKIE_CONSENT_POLICY_URL",
            "/privacy?section=cookies&lang=en",
        )
        .with_env("COOKIE_CONSENT_POLICY_LABEL", "Our cookie policy")
        .create();

    let page = app.get("/").await;

    page.assert_see(r#"<button type="submit" name="answer" value="refuse" class="js-cookie-consent-refuse cookie-consent__refuse">No, thanks</button>"#)
        .assert_see(r#"class="js-cookie-consent-agree cookie-consent__agree">Yes, that&#039;s fine</button>"#)
        // Texts are text. Markup in them is shown, not run.
        .assert_see("We&#039;d like to use &lt;b&gt;cookies&lt;/b&gt; &amp; similar.")
        .assert_see(r#"<a class="cookie-consent__policy" href="/privacy?section=cookies&amp;lang=en">Our cookie policy</a>"#);

    // The decline button comes before the button that agrees.
    let html = page.text();
    assert!(
        !html.contains("<b>cookies</b>"),
        "markup in a text must not reach the page"
    );
    assert!(
        html.find("js-cookie-consent-refuse cookie").unwrap()
            < html.find("js-cookie-consent-agree cookie").unwrap()
    );
}

#[laravel::test]
async fn the_banner_can_be_switched_off() {
    let app = configure()
        .with_env("COOKIE_CONSENT_ENABLED", "false")
        .create();

    app.get("/")
        .await
        .assert_ok()
        .assert_see("<h1>Home</h1>")
        .assert_see("enabled=false")
        .assert_dont_see("js-cookie-consent");

    // An answer given earlier is still known.
    app.get("/status")
        .cookie(COOKIE, "1")
        .await
        .assert_see("agreed agreed=true");
}

#[laravel::test]
async fn the_cookie_and_the_route_can_be_renamed() {
    let app = configure()
        .with_env("COOKIE_CONSENT_COOKIE_NAME", "acme_cookies")
        .with_env("COOKIE_CONSENT_LIFETIME", "30")
        .with_env("COOKIE_CONSENT_PATH", "legal/cookies/")
        .create();

    app.get("/")
        .await
        .assert_see(r#"data-cookie-name="acme_cookies""#)
        .assert_see(r#"action="/legal/cookies""#);

    let answered = app.post("/legal/cookies").from("/").await;
    answered
        .assert_redirect()
        .assert_cookie("acme_cookies", "1");
    let cookie = answered.header("set-cookie").unwrap().to_owned();
    assert!(cookie.contains("Max-Age=2592000"), "{cookie}");

    app.post("/cookie-consent").await.assert_not_found();

    app.get("/")
        .cookie("acme_cookies", "1")
        .await
        .assert_dont_see("js-cookie-consent");
    app.get("/")
        .cookie(COOKIE, "1")
        .await
        .assert_see("js-cookie-consent");
}

#[laravel::test]
async fn a_lifetime_longer_than_browsers_allow_is_shortened() {
    let app = configure()
        .with_env("COOKIE_CONSENT_LIFETIME", "7300")
        .create();

    let answered = app.post("/cookie-consent").from("/").await;
    let cookie = answered.header("set-cookie").unwrap().to_owned();

    // 400 days, the longest a browser keeps a cookie.
    assert!(cookie.contains("Max-Age=34560000"), "{cookie}");
}

#[laravel::test]
async fn the_application_can_change_the_settings_in_code() {
    let app = configure()
        .with_env("COOKIE_CONSENT_AGREE", "From the environment")
        .with_config(|config, _| {
            let cookies = config.section_mut::<CookieConsentConfig>();

            cookies.agree = "From the code".to_owned();
            cookies.refuse_button = true;
            cookies.policy_url = Some("https://example.com/privacy".to_owned());
        })
        .create();

    app.get("/")
        .await
        .assert_see(">From the code</button>")
        .assert_dont_see("From the environment")
        .assert_see("js-cookie-consent-refuse")
        .assert_see(r#"href="https://example.com/privacy""#);
}

#[laravel::test]
async fn settings_that_cant_work_stop_the_application_from_booting() {
    for (variable, value) in [
        ("COOKIE_CONSENT_COOKIE_NAME", "my cookie"),
        ("COOKIE_CONSENT_COOKIE_NAME", "a=b"),
        ("COOKIE_CONSENT_LIFETIME", "0"),
        ("COOKIE_CONSENT_PATH", "/"),
        ("COOKIE_CONSENT_PATH", "/{answer}"),
        ("COOKIE_CONSENT_POLICY_URL", "javascript:alert(1)"),
    ] {
        let app = configure().with_env(variable, value).create();
        let error = app.boot().await.unwrap_err().to_string();

        assert!(
            error.contains(&format!(
                "The cookie consent setting `{variable}` is invalid:"
            )),
            "{variable}={value}: {error}"
        );
    }
}

#[laravel::test]
async fn the_application_can_replace_the_banner() {
    let app = configure_in(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/override")).create();

    app.get("/")
        .await
        .assert_see(r#"<aside id="our-own-banner">"#)
        .assert_see("We use cookies. This site uses cookies to remember your preferences")
        .assert_see(r#"value="agree">Fine</button>"#)
        .assert_dont_see("js-cookie-consent");

    app.post("/cookie-consent")
        .from("/")
        .await
        .assert_cookie(COOKIE, "1");
    app.get("/")
        .cookie(COOKIE, "1")
        .await
        .assert_dont_see("our-own-banner");
}

#[middleware]
async fn with_a_nonce(request: Request, next: Next) -> Response {
    laravel::view::use_csp_nonce("r4nd0m");

    next.run(request).await
}

#[laravel::test]
async fn the_style_and_the_script_carry_the_pages_nonce() {
    let app = configure()
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(with_a_nonce);
            });
        })
        .create();

    app.get("/")
        .await
        .assert_see(r#"<style nonce="r4nd0m">"#)
        .assert_see(r#"<script nonce="r4nd0m">"#);
}

static HEARD: AtomicUsize = AtomicUsize::new(0);

#[laravel::test]
async fn a_listener_that_fails_doesnt_lose_the_answer() {
    let app = configure()
        .with_events(|events, _config| {
            events.listen(
                async |event: Event<ConsentAnswered>| -> laravel::Result<()> {
                    HEARD.fetch_add(1, Ordering::SeqCst);

                    Err(laravel::Error::msg(format!(
                        "couldn't record {}",
                        event.consent.as_str()
                    )))
                },
            );
        })
        .create();

    app.post("/cookie-consent")
        .from("/")
        .await
        .assert_redirect()
        .assert_cookie(COOKIE, "1");

    assert_eq!(HEARD.load(Ordering::SeqCst), 1);
}

#[laravel::test]
async fn without_the_provider_nobody_has_answered() {
    let app = Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/status", status);
            });
        })
        .create();

    app.get("/status")
        .cookie(COOKIE, "1")
        .await
        .assert_see("unanswered");
    app.post("/cookie-consent").await.assert_not_found();
}
