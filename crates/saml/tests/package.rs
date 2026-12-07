//! The crate inside a booted application: the routes, the hand-off from the identity
//! provider's POST, the events, the session guard, logout, metadata, settings errors and the
//! fake.

mod support;

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use laravel::auth::{Authenticatable, Authenticated, RememberToken};
use laravel::event::Event;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::model::{self, create, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_saml::{
    EncryptionAlgorithm, LogoutOrigin, SamlConfig, SamlLogin, SamlLogout, SamlServiceProvider,
    SamlUser,
};
use support::{Response, id_of, key_path};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[model]
#[derive(Authenticatable)]
struct User {
    id: i64,
    name: String,
    email: String,
    saml_idp: String,
    saml_id: String,
    #[serde(skip)]
    password: Option<PasswordHash>,
    #[serde(skip)]
    remember_token: Option<RememberToken>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

async fn log_in(event: Event<SamlLogin>) -> laravel::Result<()> {
    let saml = &event.user;
    // Without a NameID (`WANT_NAMEID=false`) there is no one to find: refuse.
    if saml.name_id.is_empty() {
        return Err(laravel::abort(403));
    }
    let found =
        User::first_where(User::saml_idp.eq(&event.idp) & User::saml_id.eq(&saml.name_id)).await?;
    let user = match found {
        Some(user) => user,
        None => {
            create!(User {
                name: saml.first("displayName").unwrap_or("Someone"),
                email: saml.first("mail").unwrap_or_default(),
                saml_idp: &event.idp,
                saml_id: &saml.name_id,
            })
            .await?
        }
    };
    event.auth::<User>().await?.login(&user).await?;
    Ok(())
}

async fn log_out(event: Event<SamlLogout>) -> laravel::Result<()> {
    event.auth::<User>().await?.logout().await
}

type SeenLogout = (String, Option<String>, Vec<String>, LogoutOrigin);

/// What the events carried, for the tests that look at them. Tests run at the same time, so
/// each finds its own by a NameID nobody else uses.
static LOGINS: Mutex<Vec<(String, SamlUser, String)>> = Mutex::new(Vec::new());
static LOGOUTS: Mutex<Vec<SeenLogout>> = Mutex::new(Vec::new());

async fn record_login(event: Event<SamlLogin>) -> laravel::Result<()> {
    LOGINS.lock().unwrap().push((
        event.idp.clone(),
        event.user.clone(),
        event.redirect_to.clone(),
    ));
    Ok(())
}

async fn record_logout(event: Event<SamlLogout>) -> laravel::Result<()> {
    LOGOUTS.lock().unwrap().push((
        event.idp.clone(),
        event.name_id.clone(),
        event.session_indexes.clone(),
        event.origin,
    ));
    Ok(())
}

fn login_of(name_id: &str) -> (String, SamlUser, String) {
    LOGINS
        .lock()
        .unwrap()
        .iter()
        .find(|(_, user, _)| user.name_id == name_id)
        .cloned()
        .expect("a login event")
}

fn logouts_of(name_id: &str) -> Vec<SeenLogout> {
    LOGOUTS
        .lock()
        .unwrap()
        .iter()
        .filter(|logout| logout.1.as_deref() == Some(name_id))
        .cloned()
        .collect()
}

async fn dashboard(Authenticated(user): Authenticated<User>) -> String {
    format!("Hello, {} <{}>", user.name, user.email)
}

async fn failure(session: Session) -> String {
    match laravel_saml::failure(&session) {
        Some(failure) => format!(
            "{} failed: {}: {}",
            failure.idp, failure.error, failure.reason
        ),
        None => "home".to_owned(),
    }
}

async fn bye() -> &'static str {
    "bye"
}

fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "sqlite://{}/saml-package-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Three identity providers: `acme` with single logout, `okta` without (as the README's test
/// uses it), and `corp`, which takes signed requests with HTTP-POST and gets signed metadata.
/// `extra` adds variables or replaces them.
fn configure_with(extra: &[(&str, &str)]) -> ApplicationBuilder {
    let mut envs: Vec<(String, String)> = [
        ("SAML2_IDPS", "acme,okta,corp".to_owned()),
        ("SAML2_ACME_IDP_ENTITYID", support::IDP_ENTITY.to_owned()),
        (
            "SAML2_ACME_IDP_SSO_URL",
            "https://idp.test/acme/sso".to_owned(),
        ),
        (
            "SAML2_ACME_IDP_SL_URL",
            "https://idp.test/acme/slo".to_owned(),
        ),
        (
            "SAML2_ACME_IDP_X509",
            format!("file://{}", key_path("idp.crt")),
        ),
        (
            "SAML2_ACME_SP_X509",
            format!("file://{}", key_path("sp.crt")),
        ),
        (
            "SAML2_ACME_SP_PRIVATEKEY",
            format!("file://{}", key_path("sp.key")),
        ),
        (
            "SAML2_OKTA_IDP_ENTITYID",
            "http://www.okta.com/exk1a2b3c4d5e6f7g8h9".to_owned(),
        ),
        (
            "SAML2_OKTA_IDP_SSO_URL",
            "https://example.okta.com/app/example_app/exk1a2b3c4d5e6f7g8h9/sso/saml".to_owned(),
        ),
        (
            "SAML2_OKTA_IDP_X509",
            format!("file://{}", key_path("idp-next.crt")),
        ),
        (
            "SAML2_CORP_IDP_ENTITYID",
            "https://corp.test/idp".to_owned(),
        ),
        ("SAML2_CORP_IDP_SSO_URL", "https://corp.test/sso".to_owned()),
        ("SAML2_CORP_IDP_SSO_BINDING", "post".to_owned()),
        (
            "SAML2_CORP_IDP_X509",
            format!("file://{}", key_path("idp-next.crt")),
        ),
        (
            "SAML2_CORP_SP_X509",
            format!("file://{}", key_path("sp-next.crt")),
        ),
        (
            "SAML2_CORP_SP_PRIVATEKEY",
            format!("file://{}", key_path("sp-next.key")),
        ),
        ("SAML2_CORP_AUTHN_REQUESTS_SIGNED", "true".to_owned()),
        ("SAML2_CORP_SIGN_METADATA", "true".to_owned()),
        ("SAML2_LOGIN_ROUTE", "/dashboard".to_owned()),
        ("SAML2_ERROR_ROUTE", "/failure".to_owned()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    for (name, value) in extra {
        envs.retain(|(existing, _)| existing != name);
        envs.push(((*name).to_owned(), (*value).to_owned()));
    }

    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env("APP_URL", support::APP_URL)
        .with_envs(envs)
        .with_providers(|providers| {
            providers.add(SamlServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_events(|events, _| {
            events.listen(log_in);
            events.listen(log_out);
            events.listen(record_login);
            events.listen(record_logout);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/dashboard", dashboard);
                route.get("/failure", failure);
                route.get("/bye", bye);
            });
        })
        .refresh_database()
}

fn create() -> Application {
    configure_with(&[]).create()
}

fn create_allowing_unsolicited() -> Application {
    configure_with(&[("SAML2_ACME_REJECT_UNSOLICITED_RESPONSES", "false")]).create()
}

/// Start a login, and return the response that holds the session cookie, the request's ID and
/// its RelayState.
async fn start_login(app: &Application, path: &str) -> (TestResponse, String, Option<String>) {
    let login = app.get(path).await;
    login.assert_redirect();
    let location = login.header("location").expect("a redirect").to_owned();
    assert!(
        location.starts_with("https://idp.test/acme/sso?SAMLRequest="),
        "{location}"
    );
    let (request, relay_state) =
        laravel_saml::__private::read_redirect(&location).expect("a request");
    (login, id_of(&request), relay_state)
}

/// Post a response to `idp` as the identity provider's page does, without the application's
/// cookies, and return where the hand-off sends the browser.
async fn hand_off(app: &Application, idp: &str, posted: &str, relay_state: Option<&str>) -> String {
    let mut form = vec![("SAMLResponse", posted.to_owned())];
    if let Some(relay_state) = relay_state {
        form.push(("RelayState", relay_state.to_owned()));
    }
    let handed_off = app.post(format!("/saml2/{idp}/acs")).form(form).await;
    handed_off.assert_status(303);
    let location = handed_off
        .header("location")
        .expect("the hand-off")
        .to_owned();
    assert!(
        location.starts_with(&format!("/saml2/{idp}/acs?saml_handoff=")),
        "{location}"
    );
    location
}

/// Post a response, then come back with the session cookie.
async fn post_response(
    app: &Application,
    session: &TestResponse,
    posted: &str,
    relay_state: Option<&str>,
) -> TestResponse {
    let location = hand_off(app, "acme", posted, relay_state).await;
    app.get(&location).with_cookies_from(session).await
}

/// Log in through `acme` as `name_id`.
async fn logged_in(app: &Application, name_id: &str) -> TestResponse {
    let (session, request_id, _) = start_login(app, "/saml2/acme/login").await;
    let mut response = Response::new(Some(&request_id));
    name_id.clone_into(&mut response.name_id);
    let done = post_response(app, &session, &response.posted(), None).await;
    done.assert_redirect_to("/dashboard");
    done.assert_authenticated();
    done
}

/// The failure the error route shows, after a redirect to it.
async fn failure_after(app: &Application, response: &TestResponse) -> String {
    response.assert_redirect_to("/failure");
    let shown = app.get("/failure").with_cookies_from(response).await;
    shown.assert_ok();
    shown.text().to_owned()
}

#[laravel::test(app = create)]
async fn a_signed_response_logs_the_user_in(app: Application) -> laravel::Result<()> {
    let (session, request_id, relay_state) =
        start_login(&app, "/saml2/acme/login?returnTo=/dashboard?tab=1").await;
    assert_eq!(relay_state.as_deref(), Some("/dashboard?tab=1"));

    let mut response = Response::new(Some(&request_id));
    response.name_id = "signed-login".to_owned();
    let done = post_response(&app, &session, &response.posted(), relay_state.as_deref()).await;
    done.assert_redirect_to("/dashboard?tab=1");

    app.get("/dashboard")
        .with_cookies_from(&done)
        .await
        .assert_ok()
        .assert_see("Hello, Jane Doe <jdoe@example.test>");

    let (idp, user, redirect_to) = login_of("signed-login");
    assert_eq!(
        (idp.as_str(), redirect_to.as_str()),
        ("acme", "/dashboard?tab=1")
    );
    assert_eq!(user.attribute("groups").expect("groups"), ["devs", "staff"]);
    assert_eq!(user.first("mail"), Some("jdoe@example.test"));
    assert_eq!(user.session_index.as_deref(), Some("_session-1"));
    assert_eq!(
        user.name_id_format.as_deref(),
        Some("urn:oasis:names:tc:SAML:2.0:nameid-format:persistent")
    );
    assert_eq!(user.issuer, support::IDP_ENTITY);
    assert_eq!(user.assertion_id, response.assertion_id);
    assert_eq!(user.raw_response, None);
    Ok(())
}

#[laravel::test(app = create)]
async fn encrypted_responses_log_in(app: Application) -> laravel::Result<()> {
    let encrypted = |request_id: &str, name_id: &str, algorithm| {
        let mut response = Response::new(Some(request_id));
        name_id.clone_into(&mut response.name_id);
        response.sign_response = true;
        response.sign_assertion = false;
        response.encrypt = Some(algorithm);
        response.encrypt_name_id = true;
        response.posted()
    };

    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let done = post_response(
        &app,
        &session,
        &encrypted(&request_id, "encrypted-gcm", EncryptionAlgorithm::Aes256Gcm),
        None,
    )
    .await;
    done.assert_redirect_to("/dashboard");
    done.assert_authenticated();
    assert_eq!(
        login_of("encrypted-gcm").1.first("displayName"),
        Some("Jane Doe")
    );

    // AES-CBC is off by default.
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let refused = post_response(
        &app,
        &session,
        &encrypted(&request_id, "encrypted-cbc", EncryptionAlgorithm::Aes128Cbc),
        None,
    )
    .await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: encryption_algorithm_not_allowed:")
    );
    Ok(())
}

fn create_allowing_cbc() -> Application {
    configure_with(&[("SAML2_ACME_ALLOW_CBC_ENCRYPTION", "true")]).create()
}

#[laravel::test(app = create_allowing_cbc)]
async fn cbc_needs_a_signed_response(app: Application) -> laravel::Result<()> {
    // Allowed and inside a signed Response: decrypted.
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let mut response = Response::new(Some(&request_id));
    response.name_id = "encrypted-cbc".to_owned();
    response.sign_response = true;
    response.encrypt = Some(EncryptionAlgorithm::Aes128Cbc);
    let done = post_response(&app, &session, &response.posted(), None).await;
    done.assert_redirect_to("/dashboard");
    done.assert_authenticated();

    // Allowed, but only the assertion inside is signed: refused before decrypting.
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let mut response = Response::new(Some(&request_id));
    response.encrypt = Some(EncryptionAlgorithm::Aes128Cbc);
    let refused = post_response(&app, &session, &response.posted(), None).await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: encryption_algorithm_not_allowed:")
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn unsigned_or_changed_responses_are_refused(app: Application) -> laravel::Result<()> {
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let mut response = Response::new(Some(&request_id));
    response.sign_assertion = false;
    let refused = post_response(&app, &session, &response.posted(), None).await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: no_signature:")
    );

    let response = Response::new(Some(&request_id));
    let changed = response.xml().replacen("jdoe-1234", "admin", 1);
    let refused = post_response(
        &app,
        &session,
        &laravel_saml::__private::base64(changed.as_bytes()),
        None,
    )
    .await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: invalid_signature:")
    );
    refused.assert_guest();

    // The failure is flashed once.
    let shown = app.get("/failure").with_cookies_from(&refused).await;
    let again = app.get("/failure").with_cookies_from(&shown).await;
    again.assert_ok().assert_see("home");
    Ok(())
}

#[laravel::test(app = create)]
async fn responses_must_answer_this_browsers_request(app: Application) -> laravel::Result<()> {
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;

    // An answer to a request of another browser, and an answer to none.
    let refused = post_response(
        &app,
        &session,
        &Response::new(Some("_someone-else")).posted(),
        None,
    )
    .await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: wrong_in_response_to:")
    );
    let refused = post_response(&app, &session, &Response::new(None).posted(), None).await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: unsolicited:")
    );

    // The right answer, then the same answer again.
    let response = Response::new(Some(&request_id));
    post_response(&app, &session, &response.posted(), None)
        .await
        .assert_redirect_to("/dashboard");
    let again = post_response(&app, &session, &response.posted(), None).await;
    assert!(
        failure_after(&app, &again)
            .await
            .starts_with("acme failed: wrong_in_response_to:")
    );

    // An answer signed by another identity provider of the application.
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let mut other = Response::new(Some(&request_id));
    other.key = support::key("idp-next.key");
    other.certificate = support::key("idp-next.crt");
    let refused = post_response(&app, &session, &other.posted(), None).await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: invalid_signature:")
    );
    Ok(())
}

#[laravel::test(app = create_allowing_unsolicited)]
async fn an_assertion_is_used_once(app: Application) -> laravel::Result<()> {
    let mut response = Response::new(None);
    response.name_id = "unsolicited-login".to_owned();
    let first = app
        .get(
            &hand_off(
                &app,
                "acme",
                &response.posted(),
                Some("/dashboard?from=portal"),
            )
            .await,
        )
        .await;
    first.assert_redirect_to("/dashboard?from=portal");
    first.assert_authenticated();

    // The same response, posted again from another browser.
    let second = app
        .get(&hand_off(&app, "acme", &response.posted(), None).await)
        .await;
    assert!(
        failure_after(&app, &second)
            .await
            .starts_with("acme failed: replayed:")
    );
    second.assert_guest();

    // Allowing unsolicited responses doesn't allow answers to other browsers' requests.
    let other = app
        .get(
            &hand_off(
                &app,
                "acme",
                &Response::new(Some("_someone-else")).posted(),
                None,
            )
            .await,
        )
        .await;
    assert!(
        failure_after(&app, &other)
            .await
            .starts_with("acme failed: wrong_in_response_to:")
    );
    Ok(())
}

/// The application as it was when SimpleSAMLphp's responses in `tests/fixtures/ssp` were made,
/// reading SimpleSAMLphp's metadata.
fn create_for_simplesamlphp() -> Application {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env("APP_URL", "http://localhost:8893")
        .with_envs([
            ("SAML2_IDPS", "ssp-both".to_owned()),
            (
                "SAML2_SSP_BOTH_IDP_METADATA",
                format!(
                    "file://{}/tests/fixtures/ssp/idp-metadata.xml",
                    env!("CARGO_MANIFEST_DIR")
                ),
            ),
            (
                "SAML2_SSP_BOTH_REJECT_UNSOLICITED_RESPONSES",
                "false".to_owned(),
            ),
            ("SAML2_LOGIN_ROUTE", "/dashboard".to_owned()),
            ("SAML2_ERROR_ROUTE", "/failure".to_owned()),
        ])
        .with_providers(|providers| {
            providers.add(SamlServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_events(|events, _| {
            events.listen(log_in);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/dashboard", dashboard);
                route.get("/failure", failure);
            });
        })
        .refresh_database()
        .create()
}

#[laravel::test(app = create_for_simplesamlphp)]
async fn a_real_response_logs_in_once(app: Application) -> laravel::Result<()> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ssp");
    let manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!(
        "{fixtures}/manifest.json"
    ))?)?;
    let issued = manifest["ssp-both-unsolicited"]["issue_instant"]
        .as_str()
        .expect("a time");
    app.travel_to(issued.parse::<Timestamp>()?);
    app.travel(std::time::Duration::from_secs(10));

    let posted = |name: &str| -> laravel::Result<String> {
        Ok(laravel_saml::__private::base64(
            std::fs::read_to_string(format!("{fixtures}/{name}.xml"))?.as_bytes(),
        ))
    };
    let first = app
        .get(&hand_off(&app, "ssp-both", &posted("ssp-both-unsolicited")?, None).await)
        .await;
    first.assert_redirect_to("/dashboard");
    app.get("/dashboard")
        .with_cookies_from(&first)
        .await
        .assert_ok()
        .assert_see("jdoe@example.test");

    let replayed = app
        .get(&hand_off(&app, "ssp-both", &posted("ssp-both-unsolicited")?, None).await)
        .await;
    assert!(
        failure_after(&app, &replayed)
            .await
            .starts_with("ssp-both failed: replayed:")
    );

    // A response to a request this application never sent.
    let solicited = app
        .get(&hand_off(&app, "ssp-both", &posted("ssp-both")?, None).await)
        .await;
    assert!(
        failure_after(&app, &solicited)
            .await
            .starts_with("ssp-both failed: wrong_in_response_to:")
    );

    // An hour later, the response has expired.
    app.travel(std::time::Duration::from_secs(3600));
    let late = app
        .get(&hand_off(&app, "ssp-both", &posted("ssp-both-unsolicited")?, None).await)
        .await;
    assert!(
        failure_after(&app, &late)
            .await
            .starts_with("ssp-both failed: expired:")
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn users_only_go_to_pages_of_this_site(app: Application) -> laravel::Result<()> {
    for (return_to, relay_state) in [
        ("https://evil.example/", None),
        ("//evil.example/", None),
        ("http://localhost.evil.example/", None),
        ("javascript:alert(1)", None),
        (
            "http://localhost/dashboard?from=absolute",
            Some("http://localhost/dashboard?from=absolute"),
        ),
    ] {
        let path = format!("/saml2/acme/login?returnTo={}", percent_encode(return_to));
        let (_, _, sent) = start_login(&app, &path).await;
        assert_eq!(sent.as_deref(), relay_state, "{return_to}");
    }

    // The identity provider's RelayState is checked as well.
    for (relay_state, goes_to) in [
        ("https://evil.example/", "/dashboard"),
        ("//evil.example/", "/dashboard"),
        ("/\\evil.example/", "/dashboard"),
        ("http://localhost@evil.example/", "/dashboard"),
        ("/dashboard?from=relay", "/dashboard?from=relay"),
    ] {
        let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
        let done = post_response(
            &app,
            &session,
            &Response::new(Some(&request_id)).posted(),
            Some(relay_state),
        )
        .await;
        done.assert_redirect_to(goes_to);
    }
    Ok(())
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

#[laravel::test(app = create)]
async fn a_hand_off_is_used_once(app: Application) -> laravel::Result<()> {
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let location = hand_off(
        &app,
        "acme",
        &Response::new(Some(&request_id)).posted(),
        None,
    )
    .await;
    app.get(&location)
        .with_cookies_from(&session)
        .await
        .assert_redirect_to("/dashboard");
    let again = app.get(&location).with_cookies_from(&session).await;
    assert!(
        failure_after(&app, &again)
            .await
            .starts_with("acme failed: expired:")
    );

    // A hand-off is for the identity provider it was posted to.
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let location = hand_off(
        &app,
        "acme",
        &Response::new(Some(&request_id)).posted(),
        None,
    )
    .await;
    let elsewhere = app
        .get(location.replacen("/acme/", "/okta/", 1))
        .with_cookies_from(&session)
        .await;
    assert!(
        failure_after(&app, &elsewhere)
            .await
            .starts_with("okta failed: expired:")
    );

    // The assertion consumer service only takes posted responses.
    let get = app
        .get("/saml2/acme/acs?SAMLResponse=x")
        .with_cookies_from(&session)
        .await;
    assert!(
        failure_after(&app, &get)
            .await
            .starts_with("acme failed: invalid_binding:")
    );

    // Only a form with one SAML message of the allowed size is kept; anything else is
    // answered 400 at once, and nothing is kept.
    for form in [
        vec![("other", "x".to_owned())],
        vec![("SAMLResponse", "not base64!".to_owned())],
        vec![
            ("SAMLResponse", Response::new(None).posted()),
            ("SAMLResponse", Response::new(None).posted()),
        ],
        vec![
            ("SAMLResponse", Response::new(None).posted()),
            ("RelayState", "x".repeat(9 * 1024)),
        ],
        vec![(
            "SAMLResponse",
            laravel_saml::__private::base64("x".repeat(600 * 1024).as_bytes()),
        )],
    ] {
        let posted = app.post("/saml2/acme/acs").form(form).await;
        posted.assert_status(400);
        assert!(posted.header("location").is_none());
    }
    Ok(())
}

#[laravel::test(app = create)]
async fn logging_out_goes_through_the_identity_provider(app: Application) -> laravel::Result<()> {
    let done = logged_in(&app, "logs-out").await;

    let logout = app
        .get("/saml2/acme/logout?returnTo=/bye")
        .with_cookies_from(&done)
        .await;
    logout.assert_redirect();
    let location = logout
        .header("location")
        .expect("to the identity provider")
        .to_owned();
    assert!(
        location.starts_with("https://idp.test/acme/slo?SAMLRequest="),
        "{location}"
    );
    let (request, relay_state) =
        laravel_saml::__private::read_redirect(&location).expect("a logout request");
    assert_eq!(relay_state.as_deref(), Some("/bye"));
    assert!(request.contains(">logs-out</saml:NameID>"), "{request}");
    assert!(request.contains("<samlp:SessionIndex>_session-1</samlp:SessionIndex>"));
    assert!(request.contains("Destination=\"https://idp.test/acme/slo\""));
    // The user is out of the application before going to the identity provider.
    logout.assert_guest();
    let logouts = logouts_of("logs-out");
    assert_eq!(logouts.len(), 1);
    assert_eq!(logouts[0].2, ["_session-1"]);
    assert_eq!(logouts[0].3, LogoutOrigin::Application);

    // The identity provider's answer, signed in the query string.
    let answer = support::logout_response(
        &id_of(&request),
        "urn:oasis:names:tc:SAML:2.0:status:Success",
    );
    let back = app
        .get(support::to_sls(
            &answer,
            true,
            Some("/bye"),
            Some("idp.key"),
        ))
        .with_cookies_from(&logout)
        .await;
    back.assert_redirect_to("/bye");
    back.assert_guest();
    // No second event for the answer.
    assert_eq!(logouts_of("logs-out").len(), 1);

    // The same answer again answers nothing.
    let again = app
        .get(support::to_sls(&answer, true, None, Some("idp.key")))
        .with_cookies_from(&back)
        .await;
    assert!(
        failure_after(&app, &again)
            .await
            .starts_with("acme failed: wrong_in_response_to:")
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn a_forged_logout_answer_is_refused(app: Application) -> laravel::Result<()> {
    let done = logged_in(&app, "keeps-session").await;
    let logout = app.get("/saml2/acme/logout").with_cookies_from(&done).await;
    let location = logout
        .header("location")
        .expect("to the identity provider")
        .to_owned();
    let (request, _) = laravel_saml::__private::read_redirect(&location).expect("a logout request");

    let answer = support::logout_response(
        &id_of(&request),
        "urn:oasis:names:tc:SAML:2.0:status:Success",
    );
    let forged = app
        .get(support::to_sls(&answer, true, None, Some("attacker.key")))
        .with_cookies_from(&logout)
        .await;
    assert!(
        failure_after(&app, &forged)
            .await
            .starts_with("acme failed: invalid_signature:")
    );
    // The user was logged out of the application before the identity provider was asked.
    forged.assert_guest();
    Ok(())
}

#[laravel::test(app = create)]
async fn the_identity_provider_logs_out_the_user_it_names(app: Application) -> laravel::Result<()> {
    let done = logged_in(&app, "named-user").await;

    // A request for someone else is answered, and changes nothing here.
    let request = support::logout_request("_idp-logout-1", "someone-else", Some("_session-1"));
    let other = app
        .get(support::to_sls(
            &request,
            false,
            Some("idp-state"),
            Some("idp.key"),
        ))
        .with_cookies_from(&done)
        .await;
    let location = other.header("location").expect("an answer").to_owned();
    assert!(
        location.starts_with("https://idp.test/acme/slo?SAMLResponse="),
        "{location}"
    );
    let (answer, relay_state) =
        laravel_saml::__private::read_redirect(&location).expect("a logout response");
    assert!(answer.contains("InResponseTo=\"_idp-logout-1\""));
    assert!(answer.contains("urn:oasis:names:tc:SAML:2.0:status:Success"));
    assert_eq!(relay_state.as_deref(), Some("idp-state"));
    other.assert_authenticated();

    // A request signed by someone else is refused.
    let request = support::logout_request("_idp-logout-2", "named-user", None);
    let forged = app
        .get(support::to_sls(&request, false, None, Some("attacker.key")))
        .with_cookies_from(&other)
        .await;
    assert!(
        failure_after(&app, &forged)
            .await
            .starts_with("acme failed: invalid_signature:")
    );
    forged.assert_authenticated();

    // The user it names, in the session it names.
    let request = support::logout_request("_idp-logout-3", "named-user", Some("_session-1"));
    let named = app
        .get(support::to_sls(&request, false, None, Some("idp.key")))
        .with_cookies_from(&forged)
        .await;
    assert!(
        named
            .header("location")
            .expect("an answer")
            .starts_with("https://idp.test/acme/slo?SAMLResponse=")
    );
    named.assert_guest();
    let logouts = logouts_of("named-user");
    assert_eq!(logouts.len(), 1);
    assert_eq!(logouts[0].3, LogoutOrigin::IdentityProvider);
    Ok(())
}

#[laravel::test(app = create)]
async fn without_single_logout_users_log_out_here(app: Application) -> laravel::Result<()> {
    let done = logged_in(&app, "local-logout").await;
    // okta has no single logout URL.
    let logout = app
        .get("/saml2/okta/logout?returnTo=/bye")
        .with_cookies_from(&done)
        .await;
    logout.assert_redirect_to("/bye");
    logout.assert_guest();
    Ok(())
}

#[laravel::test(app = create)]
async fn the_metadata_describes_the_application(app: Application) -> laravel::Result<()> {
    let metadata = app.get("/saml2/acme/metadata").await;
    metadata.assert_ok();
    metadata.assert_header_contains("content-type", "text/xml");
    let xml = metadata.text().to_owned();
    assert!(
        xml.contains(&format!("entityID=\"{}\"", support::SP_ENTITY)),
        "{xml}"
    );
    assert!(xml.contains(&format!("Location=\"{}\"", support::ACS_URL)));
    assert!(xml.contains(&format!("Location=\"{}\"", support::SLS_URL)));
    let certificate: String = support::key("sp.crt")
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    assert!(xml.contains(&certificate));
    assert!(!xml.contains("Signature"));

    let signed = app.get("/saml2/corp/metadata").await;
    signed.assert_ok();
    let signed = signed.text().to_owned();
    assert!(signed.contains("entityID=\"http://localhost/saml2/corp/metadata\""));
    assert!(signed.contains("<ds:Signature"));

    // okta has no key pair: its metadata has no certificate.
    let plain = app.get("/saml2/okta/metadata").await;
    plain.assert_ok();
    assert!(!plain.text().contains("X509Certificate"));
    Ok(())
}

#[laravel::test(app = create)]
async fn unknown_identity_providers_are_not_found(app: Application) -> laravel::Result<()> {
    app.get("/saml2/nope/login").await.assert_not_found();
    app.get("/saml2/nope/metadata").await.assert_not_found();
    app.get("/saml2/nope/acs").await.assert_not_found();
    app.post("/saml2/nope/acs")
        .form([("SAMLResponse", "x")])
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test(app = create)]
async fn login_requests_can_be_posted_and_signed(app: Application) -> laravel::Result<()> {
    let page = app.get("/saml2/corp/login?returnTo=/dashboard").await;
    page.assert_ok();
    let html = page.text().to_owned();
    assert!(html.contains("action=\"https://corp.test/sso\""), "{html}");
    let start = html
        .find("name=\"SAMLRequest\" value=\"")
        .expect("the request")
        + "name=\"SAMLRequest\" value=\"".len();
    let end = start + html[start..].find('"').expect("the value ends");
    let request = String::from_utf8(base64_decode(&html[start..end])).expect("UTF-8");
    assert!(request.contains("<ds:Signature"), "{request}");
    assert!(request.contains("Destination=\"https://corp.test/sso\""));
    assert!(request.contains("AssertionConsumerServiceURL=\"http://localhost/saml2/corp/acs\""));
    assert!(html.contains("name=\"RelayState\" value=\"/dashboard\""));
    Ok(())
}

fn base64_decode(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .expect("base64")
}

fn create_requiring_signed_responses() -> Application {
    configure_with(&[])
        .with_config(|config, _| {
            let saml = config.section_mut::<SamlConfig>();
            if let Some(acme) = saml.idps.get_mut("acme") {
                acme.security.want_messages_signed = true;
            }
        })
        .create()
}

#[laravel::test(app = create_requiring_signed_responses)]
async fn configuration_in_code_wins_over_the_environment(app: Application) -> laravel::Result<()> {
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let refused = post_response(
        &app,
        &session,
        &Response::new(Some(&request_id)).posted(),
        None,
    )
    .await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: no_signed_message:")
    );

    let mut signed = Response::new(Some(&request_id));
    signed.sign_response = true;
    post_response(&app, &session, &signed.posted(), None)
        .await
        .assert_redirect_to("/dashboard");
    Ok(())
}

#[laravel::test]
async fn settings_that_cant_work_stop_the_application() {
    let weak = format!("file://{}", key_path("weak.key"));
    let weak_certificate = format!("file://{}", key_path("weak.crt"));
    let other_certificate = format!("file://{}", key_path("sp-next.crt"));
    let cases: [(Vec<(&str, &str)>, &str); 7] = [
        (vec![("SAML2_ACME_IDP_X509", "")], "SAML2_ACME_IDP_X509"),
        (
            vec![("SAML2_ACME_IDP_ENTITYID", "")],
            "SAML2_ACME_IDP_ENTITYID",
        ),
        (
            vec![
                ("SAML2_ACME_SP_PRIVATEKEY", &weak),
                ("SAML2_ACME_SP_X509", &weak_certificate),
            ],
            "2048",
        ),
        (
            vec![("SAML2_ACME_SP_X509", &other_certificate)],
            "doesn't belong to the SP certificate",
        ),
        (
            vec![("SAML2_ACME_IDP_X509", "file:///nonexistent/idp.crt")],
            "/nonexistent/idp.crt",
        ),
        (
            vec![
                ("SAML2_ACME_IDP_X509", ""),
                (
                    "SAML2_ACME_IDP_CERT_FINGERPRINT",
                    "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01",
                ),
            ],
            "SHA-1",
        ),
        (
            vec![("SAML2_ACME_SIGNATURE_ALGORITHM", "rsa-sha1")],
            "ALLOW_SHA1",
        ),
    ];
    for (extra, expected) in cases {
        let app = configure_with(&extra).create();
        let error = app
            .boot()
            .await
            .expect_err("the settings can't work")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(error.contains("acme"), "{error}");
    }
    configure_with(&[])
        .create()
        .boot()
        .await
        .expect("these settings work");
}

#[laravel::test(app = create)]
async fn the_fake_logs_in_without_an_identity_provider(app: Application) -> laravel::Result<()> {
    let saml = laravel_saml::fake();
    // Without a user for the identity provider, the login fails as a refused one does.
    let refused = app.get("/saml2/acme/acs").await;
    assert!(
        failure_after(&app, &refused)
            .await
            .starts_with("acme failed: fake:")
    );

    let saml = saml.login_as(
        "acme",
        SamlUser::fake("faked")
            .attribute("mail", ["faked@example.test"])
            .session_index("_s"),
    );
    let done = app.get("/saml2/acme/acs").await;
    done.assert_redirect_to("/dashboard");
    app.get("/dashboard")
        .with_cookies_from(&done)
        .await
        .assert_ok()
        .assert_see("faked@example.test");

    let logout = app.get("/saml2/acme/logout").with_cookies_from(&done).await;
    logout.assert_redirect_to("/");
    logout.assert_guest();
    saml.assert_logged_out("acme");
    Ok(())
}

// --- From the independent review (finding_* failed before the fixes) -------------------------

#[laravel::test(app = create)]
async fn finding_unsolicited_login_through_an_unsigned_in_response_to(
    app: Application,
) -> laravel::Result<()> {
    // The attacker holds an identity-provider-initiated response for the victim (assertion
    // signed, no InResponseTo), which this application refuses as unsolicited by default.
    let mut victims = Response::new(None);
    victims.name_id = "victim-0001".to_owned();
    let refused = app
        .get(hand_off(&app, "acme", &victims.posted(), None).await)
        .await;
    assert!(failure_after(&app, &refused).await.contains("unsolicited"));

    // In their own browser, the attacker starts a login and reads the request ID from the
    // redirect, then names it in the unsigned Response element.
    let (login, own_request, _) = start_login(&app, "/saml2/acme/login").await;
    let mut replayed = victims.clone();
    replayed.assertion_id = format!("{}-again", victims.assertion_id);
    let forged = replayed.xml().replacen(
        "<samlp:Response ",
        &format!("<samlp:Response InResponseTo=\"{own_request}\" "),
        1,
    );
    let done = app
        .get(
            hand_off(
                &app,
                "acme",
                &laravel_saml::__private::base64(forged.as_bytes()),
                None,
            )
            .await,
        )
        .with_cookies_from(&login)
        .await;
    assert!(
        done.header("location") == Some("/failure"),
        "the unsolicited assertion logged the attacker in as victim-0001: {:?}",
        done.header("location")
    );
    assert!(failure_after(&app, &done).await.contains("unsolicited"));
    Ok(())
}

/// A Response nobody signed, with `declarations` namespace declarations on the root, a root
/// signature that is well-formed but made by no one, and `children` empty elements.
fn canonicalization_bomb(declarations: usize, children: usize, transform: &str) -> String {
    let declared: String = (0..declarations)
        .map(|index| format!(" xmlns:n{index}=\"u\""))
        .collect();
    format!(
        concat!(
            "<samlp:Response xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" ",
            "xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ",
            "xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"{declared} ID=\"_bomb\" Version=\"2.0\" ",
            "IssueInstant=\"2026-12-07T10:00:00Z\" Destination=\"http://localhost/saml2/acme/acs\">",
            "<saml:Issuer>https://idp.test/acme</saml:Issuer>",
            "<ds:Signature><ds:SignedInfo>",
            "<ds:CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>",
            "<ds:SignatureMethod Algorithm=\"http://www.w3.org/2001/04/xmldsig-more#rsa-sha256\"/>",
            "<ds:Reference URI=\"#_bomb\"><ds:Transforms>",
            "<ds:Transform Algorithm=\"http://www.w3.org/2000/09/xmldsig#enveloped-signature\"/>",
            "<ds:Transform Algorithm=\"{transform}\"/></ds:Transforms>",
            "<ds:DigestMethod Algorithm=\"http://www.w3.org/2001/04/xmlenc#sha256\"/>",
            "<ds:DigestValue>AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=</ds:DigestValue>",
            "</ds:Reference></ds:SignedInfo><ds:SignatureValue>AAAA</ds:SignatureValue></ds:Signature>",
            "<samlp:Status><samlp:StatusCode Value=\"urn:oasis:names:tc:SAML:2.0:status:Success\"/></samlp:Status>",
            "<saml:Assertion/>{children}</samlp:Response>"
        ),
        declared = declared,
        transform = transform,
        children = "<c/>".repeat(children),
    )
}

#[laravel::test(app = create)]
async fn finding_one_unauthenticated_post_costs_seconds_of_cpu(
    app: Application,
) -> laravel::Result<()> {
    // The review's 300 declarations are refused by the parser's first pass; 50 fit the limits,
    // and then the signature over SignedInfo fails before the root is canonicalized.
    for (declarations, children) in [(300, 15_000), (50, 15_000)] {
        for transform in [
            "http://www.w3.org/2001/10/xml-exc-c14n#",
            "http://www.w3.org/TR/2001/REC-xml-c14n-20010315",
        ] {
            let bomb = canonicalization_bomb(declarations, children, transform);
            let location = hand_off(
                &app,
                "acme",
                &laravel_saml::__private::base64(bomb.as_bytes()),
                None,
            )
            .await;
            let started = Instant::now();
            let refused = app.get(&location).await; // no cookie, no key, no signature
            let spent = started.elapsed();
            let shown = failure_after(&app, &refused).await;
            eprintln!("{} bytes, {transform}: {spent:?} -> {shown}", bomb.len());
            assert!(
                spent.as_millis() < 500,
                "an unsigned {} byte message took {spent:?} before it was refused ({shown})",
                bomb.len()
            );
        }
    }
    Ok(())
}

#[laravel::test(app = create)]
async fn finding_one_unauthenticated_get_costs_seconds_of_cpu(
    app: Application,
) -> laravel::Result<()> {
    // HTTP-Redirect to the sls route: one GET, 64 KB of query string, 20,000 attributes on
    // one element.
    let attributes: String = (0..20_000).map(|index| format!(" a{index}=\"\"")).collect();
    let bomb = format!(
        "<samlp:LogoutRequest xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\"{attributes}/>"
    );
    let path = support::to_sls(&bomb, false, None, None);
    eprintln!("query string: {} bytes", path.len());
    let started = Instant::now();
    let refused = app.get(&path).await;
    let spent = started.elapsed();
    let shown = failure_after(&app, &refused).await;
    eprintln!("{spent:?} -> {shown}");
    assert!(
        spent.as_millis() < 500,
        "an unsigned GET took {spent:?} before it was refused ({shown})"
    );
    Ok(())
}

#[laravel::test(app = create)]
async fn finding_hand_off_keeps_any_unauthenticated_body(app: Application) -> laravel::Result<()> {
    // 1.9 MB of anything, no SAML field, no cookie.
    let junk = "x".repeat(1_900_000);
    let posted = app
        .post("/saml2/acme/acs")
        .form([("junk", junk.as_str())])
        .await;
    posted.assert_status(400);
    assert!(
        posted.header("location").is_none(),
        "a form without SAML fields was kept under one unauthenticated POST"
    );
    Ok(())
}

fn create_signing_logout_responses() -> Application {
    configure_with(&[("SAML2_ACME_LOGOUT_RESPONSE_SIGNED", "true")]).create()
}

#[laravel::test(app = create_signing_logout_responses)]
async fn finding_unsigned_logout_request_gets_a_signed_answer(
    app: Application,
) -> laravel::Result<()> {
    let forged = support::logout_request("_attacker-chosen-id", "anyone", None);
    let answer = app
        .get(support::to_sls(
            &forged,
            false,
            Some("https://evil.example/next"),
            None,
        ))
        .await;
    let location = answer.header("location").unwrap_or_default().to_owned();
    let signed_for_attacker = location.starts_with("https://idp.test/acme/slo?SAMLResponse=")
        && location.contains("&Signature=")
        && location.contains("RelayState=https%3A%2F%2Fevil.example%2Fnext");
    assert!(
        !signed_for_attacker,
        "an unsigned, forged LogoutRequest got a LogoutResponse signed with the SP key, for the \
         attacker's ID and RelayState"
    );
    assert!(
        failure_after(&app, &answer)
            .await
            .starts_with("acme failed: no_signed_message:")
    );

    // A signed one gets a signed answer.
    let request = support::logout_request("_signed-request", "anyone", None);
    let answer = app
        .get(support::to_sls(&request, false, None, Some("idp.key")))
        .await;
    let location = answer.header("location").unwrap_or_default().to_owned();
    assert!(
        location.starts_with("https://idp.test/acme/slo?SAMLResponse=")
            && location.contains("&Signature="),
        "{location}"
    );
    Ok(())
}

fn create_taking_unsigned_logout_requests() -> Application {
    configure_with(&[
        ("SAML2_ACME_LOGOUT_RESPONSE_SIGNED", "true"),
        ("SAML2_ACME_WANT_LOGOUT_REQUESTS_SIGNED", "false"),
    ])
    .create()
}

#[laravel::test(app = create_taking_unsigned_logout_requests)]
async fn an_unsigned_logout_request_gets_an_unsigned_answer(
    app: Application,
) -> laravel::Result<()> {
    let request = support::logout_request("_unsigned-request", "anyone", None);
    let answer = app.get(support::to_sls(&request, false, None, None)).await;
    let location = answer.header("location").unwrap_or_default().to_owned();
    assert!(
        location.starts_with("https://idp.test/acme/slo?SAMLResponse="),
        "{location}"
    );
    assert!(!location.contains("Signature="), "{location}");
    Ok(())
}

#[laravel::test(app = create)]
async fn a_logout_request_is_used_once(app: Application) -> laravel::Result<()> {
    let request = support::logout_request("_used-once", "anyone", None);
    let path = support::to_sls(&request, false, None, Some("idp.key"));
    let first = app.get(&path).await;
    assert!(
        first
            .header("location")
            .unwrap_or_default()
            .starts_with("https://idp.test/acme/slo?SAMLResponse=")
    );
    let again = app.get(&path).await;
    assert!(
        failure_after(&app, &again)
            .await
            .starts_with("acme failed: replayed:")
    );
    Ok(())
}

/// returnTo values and whether they may be used (APP_URL is http://localhost).
#[laravel::test(app = create)]
async fn sound_return_to_edge_cases(app: Application) -> laravel::Result<()> {
    let cases: &[(&str, bool)] = &[
        ("/\t/evil.example/", false),
        ("/\n/evil.example/", false),
        (" //evil.example/", false),
        ("\u{3000}//evil.example/", false),
        ("/%09/evil.example/", true), // a path on this site
        ("/%2F/evil.example/", true), // a path on this site
        ("https://localhost/", false),
        ("HTTP://LOCALHOST/x", true),
        ("http://localhost#@evil.example", true), // host localhost, fragment @evil.example
        ("http://localhost%40evil.example/", false),
        ("http:/evil.example", false),
        ("http://localhost:80/", false),
        ("http://localhost./", false),
        ("data:text/html,x", false),
    ];
    let mut wrong = Vec::new();
    for (return_to, allowed) in cases {
        let (_, _, relay_state) = start_login(
            &app,
            &format!("/saml2/acme/login?returnTo={}", percent_encode(return_to)),
        )
        .await;
        if relay_state.is_some() != *allowed {
            wrong.push(format!("{return_to:?}: relay state {relay_state:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// A RelayState that isn't ASCII becomes the Location header after the login.
#[laravel::test(app = create)]
async fn non_ascii_relay_state_after_login(app: Application) -> laravel::Result<()> {
    let (session, request_id, _) = start_login(&app, "/saml2/acme/login").await;
    let done = post_response(
        &app,
        &session,
        &Response::new(Some(&request_id)).posted(),
        Some("/caf\u{e9}?q=\u{1f600}"),
    )
    .await;
    // Percent-encoded, and the login went through, rather than a 500 after the assertion was
    // used.
    done.assert_redirect_to("/caf%C3%A9?q=%F0%9F%98%80");
    done.assert_authenticated();

    // The same for returnTo.
    let (_, _, relay_state) = start_login(
        &app,
        &format!(
            "/saml2/acme/login?returnTo={}",
            percent_encode("/caf\u{e9}")
        ),
    )
    .await;
    assert_eq!(relay_state.as_deref(), Some("/caf%C3%A9"));
    Ok(())
}

fn create_throttled() -> Application {
    configure_with(&[("SAML2_ROUTES_THROTTLE", "5")]).create()
}

#[laravel::test(app = create_throttled)]
async fn the_routes_are_throttled(app: Application) -> laravel::Result<()> {
    for _ in 0..5 {
        app.get("/saml2/acme/metadata").await.assert_ok();
    }
    app.get("/saml2/acme/metadata").await.assert_status(429);
    app.post("/saml2/acme/acs")
        .form([("SAMLResponse", Response::new(None).posted())])
        .await
        .assert_status(429);
    Ok(())
}

/// The test in the README's "Testing your application", with this file's `User`.
#[laravel::test(app = create)]
async fn users_log_in_with_okta(app: Application) -> laravel::Result<()> {
    let saml = laravel_saml::fake().login_as(
        "okta",
        SamlUser::fake("00u1a2b3c4")
            .attribute("mail", ["jane@example.com"])
            .attribute("displayName", ["Jane Doe"]),
    );

    app.get("/saml2/okta/login").await.assert_redirect();
    saml.assert_redirected("okta");

    let response = app.get("/saml2/okta/acs").await;
    response.assert_redirect();

    app.get("/dashboard")
        .with_cookies_from(&response)
        .await
        .assert_ok();
    app.assert_database_has(
        "users",
        json!({ "email": "jane@example.com", "saml_id": "00u1a2b3c4" }),
    )
    .await;

    Ok(())
}
