//! The client inside a booted application: every sign-in flow, the token kept in the session
//! or the cache, the API's requests as Salesforce receives them, its answers and errors, and
//! the routes of the web server flow. Salesforce is faked with the HTTP client's fake.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::foundation::ApplicationBuilder;
use laravel::http::client::{self, FakeHandler, FakeResponse, Request as SentRequest};
use laravel::http::{Json, Method};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel_salesforce::{
    AuthMethod, Error, Salesforce, SalesforceConfig, SalesforceServiceProvider, TokenStorage,
};
use ring::signature::{KeyPair, RSA_PKCS1_2048_8192_SHA256, RsaKeyPair, UnparsedPublicKey};
use serde_json::{Value, json};

const KEY: &str = "3MVG9fake.consumer.key";
const SECRET: &str = "consumer-secret-123";
const LOGIN: &str = "https://login.salesforce.com";
const INSTANCE: &str = "https://example.my.salesforce.com";
const IDENTITY: &str = "https://login.salesforce.com/id/00Dx0000000BV7z/005x00000012Q9P";
const FIRST: &str = "test-access-token-first";
const SECOND: &str = "test-access-token-second";
const REFRESH: &str = "test-refresh-token";

// The answers Salesforce gives.

fn token(access: &str, refresh: Option<&str>) -> FakeResponse {
    let mut token = json!({
        "access_token": access,
        "signature": "test-signature-not-a-real-one",
        "scope": "api refresh_token",
        "instance_url": INSTANCE,
        "id": IDENTITY,
        "token_type": "Bearer",
        "issued_at": "1278448101416",
    });
    if let Some(refresh) = refresh {
        token["refresh_token"] = json!(refresh);
    }
    client::response().json(token)
}

fn versions() -> Value {
    json!([
        { "label": "Summer '24", "url": "/services/data/v61.0", "version": "61.0" },
        { "label": "Winter '25", "url": "/services/data/v62.0", "version": "62.0" },
        { "label": "Spring '14", "url": "/services/data/v30.0", "version": "30.0" },
    ])
}

fn account(id: &str, name: &str) -> Value {
    json!({
        "attributes": { "type": "Account", "url": format!("/services/data/v62.0/sobjects/Account/{id}") },
        "Id": id,
        "Name": name,
    })
}

fn page(records: Vec<Value>, next: Option<&str>) -> Value {
    let mut page = json!({ "totalSize": 3, "done": next.is_none(), "records": records });
    if let Some(next) = next {
        page["nextRecordsUrl"] = json!(next);
    }
    page
}

fn expired() -> FakeResponse {
    client::response().status(401).json(
        json!([{ "message": "Session expired or invalid", "errorCode": "INVALID_SESSION_ID" }]),
    )
}

fn api(path: &str) -> String {
    format!("{INSTANCE}/services/data/v62.0/{path}")
}

fn is_form(request: &SentRequest) -> bool {
    request
        .header("content-type")
        .is_some_and(|kind| kind.starts_with("application/x-www-form-urlencoded"))
}

fn query_of(url: &str) -> HashMap<String, String> {
    url::Url::parse(url)
        .expect("a URL")
        .query_pairs()
        .into_owned()
        .collect()
}

// The applications.

fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(SalesforceServiceProvider);
        })
        .with_env("SF_CONSUMER_KEY", KEY)
        .with_env("SF_CONSUMER_SECRET", SECRET)
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/accounts", accounts);
                route.get("/connected", connected);
                route.get("/sign-out", sign_out);
                route.get("/forget", forget);
                route.post("/sign-in", sign_in_with_password);
            });
            routing.api(|route| {
                route.get("/accounts", accounts);
            });
        })
}

/// The username-password flow, with the token in the cache.
fn password() -> ApplicationBuilder {
    base()
        .with_env("SF_AUTH_METHOD", "UserPassword")
        .with_env("SF_USERNAME", "integration@example.com")
        .with_env("SF_PASSWORD", "hunter2")
        .with_env("SF_SECURITY_TOKEN", "TOKEN123")
        .with_env("SF_STORAGE", "cache")
}

fn password_app() -> Application {
    password().create()
}

/// The web server flow, with the token in the session: the defaults.
fn web() -> ApplicationBuilder {
    base()
        .with_env("SF_CALLBACK_URI", "http://localhost/salesforce/callback")
        .with_env("SF_SCOPE", "api refresh_token")
}

fn web_app() -> Application {
    web().create()
}

// The application's handlers.

/// `GET /accounts`: every account.
pub async fn accounts() -> laravel::Result<Json<Value>> {
    let accounts: Vec<Value> = laravel_salesforce::query("SELECT Id, Name FROM Account")
        .get()
        .await?;

    Ok(Json(json!(accounts)))
}

/// `GET /connected`: whether a token is stored.
pub async fn connected() -> laravel::Result<String> {
    Ok(laravel_salesforce::has_token().await?.to_string())
}

/// `GET /sign-out`: revokes the token.
pub async fn sign_out() -> laravel::Result<String> {
    laravel_salesforce::revoke().await?;
    Ok("signed out".to_owned())
}

/// `GET /forget`: forgets the token without telling Salesforce.
pub async fn forget() -> laravel::Result<String> {
    laravel_salesforce::forget().await?;
    Ok("forgotten".to_owned())
}

/// What `POST /sign-in` takes: a person's own Salesforce username and password.
#[laravel::input]
struct SignIn {
    username: String,
    password: String,
}

/// `POST /sign-in`: signs in as the person, as the README's handler does.
pub async fn sign_in_with_password(request: laravel::http::Request) -> laravel::Result<String> {
    let form: SignIn = request.parse()?;
    laravel_salesforce::authenticate_user(&form.username, &form.password).await?;
    Ok("signed in".to_owned())
}

/// A pattern and the fake answer to requests that match it.
fn answer(pattern: impl Into<String>, fake: impl Into<FakeHandler>) -> (String, FakeHandler) {
    (pattern.into(), fake.into())
}

/// Salesforce for an application that signed in with the password flow: its token endpoint,
/// versions, and these other answers first.
fn signed_in(answers: Vec<(String, FakeHandler)>) -> client::HttpFake {
    let mut http = client::fake().prevent_stray_requests();
    for (pattern, answer) in answers {
        http = http.with(&pattern, answer);
    }
    http.with(
        &format!("{LOGIN}/services/oauth2/token"),
        token(FIRST, None),
    )
    .with(&format!("{INSTANCE}/services/data"), versions())
}

// The username-password flow.

#[laravel::test(app = password_app)]
async fn the_password_flow_signs_in_by_itself_and_keeps_the_token(
    _app: Application,
) -> laravel::Result<()> {
    let http = signed_in(vec![answer(
        format!("{INSTANCE}/services/data/v62.0/query*"),
        client::response().json(page(vec![account("001A", "Acme")], None)),
    )]);

    let first = laravel_salesforce::query("SELECT Id, Name FROM Account").await?;
    let second = laravel_salesforce::query("SELECT Id, Name FROM Account").await?;

    assert_eq!(first.records[0]["Name"], "Acme");
    assert_eq!(first, second);

    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.url() == "https://login.salesforce.com/services/oauth2/token"
            && is_form(request)
            && request.header("accept") == Some("application/json")
            && request.data()
                == json!({
                    "grant_type": "password",
                    "client_id": KEY,
                    "client_secret": SECRET,
                    "username": "integration@example.com",
                    "password": "hunter2TOKEN123",
                })
    });
    // The newest version the instance offers, out of order.
    http.assert_sent(|request| {
        request.url() == "https://example.my.salesforce.com/services/data"
            && request.has_header("authorization", &format!("Bearer {FIRST}"))
    });
    http.assert_sent(|request| {
        request.method() == Method::GET
            && request.url()
                == "https://example.my.salesforce.com/services/data/v62.0/query?q=SELECT+Id%2C+Name+FROM+Account"
            && request.has_header("authorization", &format!("Bearer {FIRST}"))
            && request.header("accept") == Some("application/json")
    });
    // Signed in once: the second query used the token in the cache.
    http.assert_sent_count(4);

    let token = laravel_salesforce::token().await?;
    assert_eq!(token.instance_url(), INSTANCE);
    assert_eq!(token.api_version(), Some("62.0"));
    assert_eq!(token.user_id(), Some("005x00000012Q9P"));
    assert_eq!(
        laravel_salesforce::base_url().await?,
        "https://example.my.salesforce.com/services/data/v62.0"
    );

    Ok(())
}

#[laravel::test(app = password_app)]
async fn an_expired_session_signs_in_again_and_sends_the_request_once_more(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            &format!("{LOGIN}/services/oauth2/token"),
            client::sequence()
                .push(token(FIRST, None))
                .push(token(SECOND, None)),
        )
        .with(&format!("{INSTANCE}/services/data"), versions())
        .with(
            &format!("{INSTANCE}/services/data/v62.0/limits"),
            |request: &SentRequest| {
                if request.has_header("authorization", &format!("Bearer {FIRST}")) {
                    expired()
                } else {
                    client::response()
                        .json(json!({ "DailyApiRequests": { "Max": 15000, "Remaining": 14998 } }))
                }
            },
        );

    let limits = laravel_salesforce::limits().await?;

    assert_eq!(limits["DailyApiRequests"].remaining, 14998);
    assert_eq!(limits["DailyApiRequests"].used(), 2);
    http.assert_sent(|request| {
        request.url().ends_with("/limits")
            && request.has_header("authorization", &format!("Bearer {SECOND}"))
    });
    // Signed in, found the version, called limits, signed in again, called limits again.
    http.assert_sent_count(5);

    // The new token is the one kept.
    assert_eq!(laravel_salesforce::token().await?.access_token(), SECOND);

    Ok(())
}

#[laravel::test(app = password_app)]
async fn a_wrong_password_says_what_salesforce_said(_app: Application) {
    let _http = client::fake().prevent_stray_requests().with(
        &format!("{LOGIN}/services/oauth2/token"),
        client::response().status(400).json(
            json!({ "error": "invalid_grant", "error_description": "authentication failure" }),
        ),
    );

    let error = laravel_salesforce::query("SELECT Id FROM Account")
        .await
        .expect_err("the password is wrong");

    assert!(matches!(
        &error,
        Error::Authentication { status: 400, error, description }
            if error == "invalid_grant" && description.as_deref() == Some("authentication failure")
    ));
    assert_eq!(
        error.to_string(),
        "Salesforce refused to sign in: invalid_grant (authentication failure)"
    );
}

#[laravel::test]
async fn a_flow_without_its_credentials_names_the_variable_to_set() {
    let app = base()
        .with_env("SF_AUTH_METHOD", "UserPassword")
        .with_env("SF_STORAGE", "memory")
        .create();

    app.scope(async || {
        let _http = client::fake().prevent_stray_requests();

        let error = laravel_salesforce::authenticate().await.unwrap_err();
        assert!(
            matches!(error, Error::MissingConfig("SF_USERNAME")),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            "Salesforce can't be used without `SF_USERNAME`. Set it in your `.env` file."
        );
    })
    .await;
}

// Refused sign-ins cool down.

fn refused() -> FakeResponse {
    client::response()
        .status(400)
        .json(json!({ "error": "invalid_grant", "error_description": "authentication failure" }))
}

fn token_requests(http: &client::HttpFake) -> usize {
    http.sent()
        .iter()
        .filter(|request| request.url().ends_with("/services/oauth2/token"))
        .count()
}

fn is_refused(result: &Result<impl std::fmt::Debug, Error>) -> bool {
    matches!(
        result,
        Err(Error::Authentication { status: 400, error, description })
            if error == "invalid_grant" && description.as_deref() == Some("authentication failure")
    )
}

#[laravel::test(app = password_app)]
async fn a_refused_sign_in_isnt_tried_again_until_the_cool_down_ends(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_time();
    let accepted = Arc::new(AtomicBool::new(false));
    let http = client::fake()
        .prevent_stray_requests()
        .with(&format!("{LOGIN}/services/oauth2/token"), {
            let accepted = Arc::clone(&accepted);
            move |_: &SentRequest| {
                if accepted.load(Ordering::SeqCst) {
                    token(FIRST, None)
                } else {
                    refused()
                }
            }
        })
        .with(&format!("{INSTANCE}/services/data"), versions())
        .with(&format!("{INSTANCE}/services/data/v62.0/limits"), json!({}));

    // Five calls, one sign-in: the others get Salesforce's answer without asking it again.
    for _ in 0..5 {
        assert!(is_refused(&laravel_salesforce::limits().await));
    }
    assert!(is_refused(&laravel_salesforce::authenticate().await));
    assert_eq!(token_requests(&http), 1);

    // A second before the cool-down ends, it still holds.
    app.travel(59.seconds());
    assert!(is_refused(&laravel_salesforce::limits().await));
    assert_eq!(token_requests(&http), 1);

    // When it ends, the next call tries once more, and the cool-down starts again.
    app.travel(1.seconds());
    assert!(is_refused(&laravel_salesforce::limits().await));
    assert!(is_refused(&laravel_salesforce::limits().await));
    assert_eq!(token_requests(&http), 2);

    // Once Salesforce accepts the credentials, as after an administrator unlocked the user, the
    // first call after the cool-down signs in, and the cool-down is over.
    accepted.store(true, Ordering::SeqCst);
    app.travel(60.seconds());
    laravel_salesforce::limits().await?;
    laravel_salesforce::forget().await?;
    laravel_salesforce::limits().await?;
    assert_eq!(token_requests(&http), 4);

    Ok(())
}

#[laravel::test]
async fn the_cool_down_can_be_switched_off() {
    let app = password().with_env("SF_LOGIN_RETRY_SECONDS", "0").create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(&format!("{LOGIN}/services/oauth2/token"), refused());

        for _ in 0..3 {
            assert!(is_refused(&laravel_salesforce::limits().await));
        }
        assert_eq!(token_requests(&http), 3);
    })
    .await;
}

#[laravel::test(app = password_app)]
async fn only_a_refusal_of_the_credentials_starts_the_cool_down(_app: Application) {
    let http = client::fake().prevent_stray_requests().with(
        &format!("{LOGIN}/services/oauth2/token"),
        client::sequence()
            .push(503)
            .push(
                client::response()
                    .status(500)
                    .json(json!({ "error": "server_error" })),
            )
            .push(client::failed_connection())
            .push(client::failed_connection())
            .push(refused()),
    );

    // A server error or a lost connection may pass, so each call tries again.
    assert!(matches!(
        laravel_salesforce::limits().await,
        Err(Error::Authentication { status: 503, .. })
    ));
    assert!(matches!(
        laravel_salesforce::limits().await,
        Err(Error::Authentication { status: 500, .. })
    ));
    assert!(matches!(
        laravel_salesforce::limits().await,
        Err(Error::Unreachable { .. })
    ));
    assert!(matches!(
        laravel_salesforce::limits().await,
        Err(Error::Unreachable { .. })
    ));
    // A refusal doesn't.
    assert!(is_refused(&laravel_salesforce::limits().await));
    assert!(is_refused(&laravel_salesforce::limits().await));
    assert_eq!(token_requests(&http), 5);
}

#[laravel::test]
async fn other_credentials_are_tried_at_once_and_their_token_is_shared() {
    let app = password().with_env("SF_PASSWORD", "wrong").create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(
                &format!("{LOGIN}/services/oauth2/token"),
                |request: &SentRequest| {
                    if request.data()["password"] == "rightTOKEN123" {
                        token(FIRST, None)
                    } else {
                        refused()
                    }
                },
            )
            .with(&format!("{INSTANCE}/services/data"), versions())
            .with(&format!("{INSTANCE}/services/data/v62.0/limits"), json!({}));

        assert!(is_refused(&laravel_salesforce::limits().await));
        assert!(is_refused(&laravel_salesforce::limits().await));
        assert_eq!(token_requests(&http), 1);

        // The application after its password was fixed: the same cache, another configuration.
        let mut config = laravel::config().section::<SalesforceConfig>().clone();
        config.password = Some("right".to_owned());
        let fixed = Salesforce::new(config);

        fixed.limits().await.unwrap();
        assert_eq!(token_requests(&http), 2);
        // The token it got is in the shared cache, so the application calls with it.
        laravel_salesforce::limits().await.unwrap();
        assert_eq!(token_requests(&http), 2);
    })
    .await;
}

#[laravel::test(app = password_app)]
async fn a_refusal_of_one_users_password_doesnt_hold_for_another(_app: Application) {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            &format!("{LOGIN}/services/oauth2/token"),
            |request: &SentRequest| {
                if request.data()["password"] == "right" {
                    token(FIRST, None)
                } else {
                    refused()
                }
            },
        )
        .with(&format!("{INSTANCE}/services/data"), versions());

    assert!(is_refused(
        &laravel_salesforce::authenticate_user("ops@example.com", "wrong").await
    ));
    assert!(is_refused(
        &laravel_salesforce::authenticate_user("ops@example.com", "wrong").await
    ));
    assert_eq!(token_requests(&http), 1);

    laravel_salesforce::authenticate_user("ops@example.com", "right")
        .await
        .expect("another password is tried at once");
    assert_eq!(token_requests(&http), 2);
}

/// The username-password flow with a wrong password, and tokens in the session: the default.
fn wrong_password_in_session() -> ApplicationBuilder {
    base()
        .with_env("SF_AUTH_METHOD", "UserPassword")
        .with_env("SF_USERNAME", "integration@example.com")
        .with_env("SF_PASSWORD", "wrong")
}

fn wrong_password_in_session_app() -> Application {
    wrong_password_in_session().create()
}

#[laravel::test(app = wrong_password_in_session_app)]
async fn a_refusal_of_the_applications_account_holds_in_every_session(app: Application) {
    app.freeze_time();
    let http = client::fake()
        .prevent_stray_requests()
        .with(&format!("{LOGIN}/services/oauth2/token"), refused());

    // Five visitors, each with a session of their own, and one sign-in: the cache keeps the
    // refusal for all of them, not their sessions. `Error::Authentication` answers 502.
    for _ in 0..5 {
        let response = app.get("/accounts").await;
        response.assert_status(502);
        assert!(response.session("salesforce_refusal").is_none());
    }
    assert_eq!(token_requests(&http), 1);

    // Forgetting the token, as signing out does, doesn't end the cool-down.
    app.get("/forget").await.assert_status(200);
    app.travel(59.seconds());
    app.get("/accounts").await.assert_status(502);
    assert_eq!(token_requests(&http), 1);

    // When it ends, the next visitor tries once more, and the cool-down starts again.
    app.travel(1.seconds());
    for _ in 0..3 {
        app.get("/accounts").await.assert_status(502);
    }
    assert_eq!(token_requests(&http), 2);
}

#[laravel::test(app = wrong_password_in_session_app)]
async fn a_refusal_of_a_persons_own_password_is_kept_in_their_session(app: Application) {
    let http = client::fake()
        .prevent_stray_requests()
        .with(&format!("{LOGIN}/services/oauth2/token"), refused());
    let form = json!({ "username": "ops@example.com", "password": "wrong" });

    let first = app.post("/sign-in").form(&form).await;
    first.assert_status(502);
    assert!(first.session("salesforce_refusal").is_some());
    app.post("/sign-in")
        .form(&form)
        .with_cookies_from(&first)
        .await
        .assert_status(502);
    assert_eq!(token_requests(&http), 1);

    // It is kept where the person's token is, so another session tries again.
    app.post("/sign-in").form(&form).await.assert_status(502);
    assert_eq!(token_requests(&http), 2);

    // And the application's own account wasn't refused.
    app.get("/accounts")
        .with_cookies_from(&first)
        .await
        .assert_status(502);
    assert_eq!(token_requests(&http), 3);
}

#[laravel::test]
async fn without_a_cache_store_that_keeps_it_a_refusal_is_kept_with_the_token() {
    // A store that isn't defined, and one that keeps nothing.
    for store in ["missing", "discard"] {
        let app = wrong_password_in_session()
            .with_env("SF_CACHE_STORE", store)
            .create();

        app.scope(async || {
            let http = client::fake()
                .prevent_stray_requests()
                .with(&format!("{LOGIN}/services/oauth2/token"), refused());

            let first = app.get("/accounts").await;
            first.assert_status(502);
            assert!(first.session("salesforce_refusal").is_some(), "{store}");
            app.get("/accounts")
                .with_cookies_from(&first)
                .await
                .assert_status(502);
            assert_eq!(token_requests(&http), 1, "{store}");

            app.get("/accounts").await.assert_status(502);
            assert_eq!(token_requests(&http), 2, "{store}");
        })
        .await;
    }
}

#[laravel::test]
async fn a_refused_jwt_assertion_cools_down_too() {
    let app = base()
        .with_env("SF_AUTH_METHOD", "OAuthJWT")
        .with_env("SF_USERNAME", "someone@example.com")
        .with_env("SF_PRIVATE_KEY_PATH", "tests/keys/private-key.pem")
        .with_env("SF_STORAGE", "memory")
        .create();

    app.scope(async || {
        let http = client::fake().prevent_stray_requests().with(
            &format!("{LOGIN}/services/oauth2/token"),
            client::response()
                .status(400)
                .json(json!({ "error": "invalid_grant", "error_description": "user hasn't approved this consumer" })),
        );

        for _ in 0..3 {
            let error = laravel_salesforce::query("SELECT Id FROM Account").await.unwrap_err();
            assert_eq!(
                error.to_string(),
                "Salesforce refused to sign in: invalid_grant (user hasn't approved this consumer)"
            );
        }
        assert_eq!(token_requests(&http), 1);
    })
    .await;
}

// The JWT bearer flow and the client credentials flow.

fn public_key() -> Vec<u8> {
    let pem = include_str!("keys/private-key.pem");
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let pair = RsaKeyPair::from_pkcs8(&STANDARD.decode(body).unwrap()).unwrap();

    pair.public_key().as_ref().to_vec()
}

#[laravel::test]
async fn the_jwt_flow_posts_an_assertion_signed_with_the_private_key() {
    let app = base()
        .with_env("SF_AUTH_METHOD", "OAuthJWT")
        .with_env("SF_USERNAME", "integration@example.com")
        .with_env("SF_PRIVATE_KEY_PATH", "tests/keys/private-key.pem")
        .with_env("SF_STORAGE", "memory")
        .with_env("SF_API_VERSION", "61.0")
        .create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(
                &format!("{LOGIN}/services/oauth2/token"),
                token(FIRST, None),
            )
            .with(
                &format!("{INSTANCE}/services/data/v61.0/sobjects"),
                json!({ "encoding": "UTF-8", "maxBatchSize": 200, "sobjects": [] }),
            );

        let now = laravel::now().timestamp().as_second();
        let global = laravel_salesforce::describe_global().await.unwrap();
        assert_eq!(global["maxBatchSize"], 200);

        let sent = http.sent();
        let token_request = &sent[0];
        assert_eq!(
            token_request.url(),
            "https://login.salesforce.com/services/oauth2/token"
        );
        assert!(is_form(token_request));
        let form = token_request.data();
        assert_eq!(
            form["grant_type"],
            "urn:ietf:params:oauth:grant-type:jwt-bearer"
        );

        let assertion = form["assertion"].as_str().unwrap();
        let (signed, signature) = assertion.rsplit_once('.').unwrap();
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public_key())
            .verify(
                signed.as_bytes(),
                &URL_SAFE_NO_PAD.decode(signature).unwrap(),
            )
            .expect("the assertion is signed with the private key");

        let part = |index: usize| -> Value {
            serde_json::from_slice(
                &URL_SAFE_NO_PAD
                    .decode(assertion.split('.').nth(index).unwrap())
                    .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(part(0)["alg"], "RS256");
        let claims = part(1);
        assert_eq!(claims["iss"], KEY);
        assert_eq!(claims["sub"], "integration@example.com");
        assert_eq!(claims["aud"], LOGIN);
        let expires = claims["exp"].as_i64().unwrap();
        assert!(
            (now + 170..=now + 190).contains(&expires),
            "{expires} vs {now}"
        );

        // With a version in the configuration, no version is looked up, and the token says the
        // configured one.
        http.assert_sent_count(2);
        let token = laravel_salesforce::token().await.unwrap();
        assert_eq!(token.api_version(), Some("61.0"));
        http.assert_sent_count(2);
    })
    .await;
}

#[laravel::test]
async fn the_jwt_flow_signs_in_at_a_configured_instance_as_forrest_does() {
    let app = base()
        .with_env("SF_AUTH_METHOD", "OAuthJWT")
        .with_env("SF_USERNAME", "integration@example.com")
        .with_env(
            "SF_PRIVATE_KEY",
            include_str!("keys/private-key.pem").replace('\n', "\\n"),
        )
        .with_env("SF_INSTANCE_URL", INSTANCE)
        .with_env("SF_STORAGE", "memory")
        .create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(
                &format!("{INSTANCE}/services/oauth2/token"),
                token(FIRST, None),
            )
            .with(&format!("{INSTANCE}/services/data"), versions());

        let token = laravel_salesforce::authenticate().await.unwrap();

        assert_eq!(token.api_version(), Some("62.0"));
        http.assert_sent(|request| {
            request.url() == "https://example.my.salesforce.com/services/oauth2/token"
                && query_of(&format!(
                    "http://x/?{}",
                    String::from_utf8_lossy(request.body())
                ))["assertion"]
                    .split('.')
                    .count()
                    == 3
        });
    })
    .await;
}

#[laravel::test]
async fn the_client_credentials_flow_signs_in_at_the_my_domain() {
    let app = base()
        .with_env("SF_AUTH_METHOD", "ClientCredentials")
        .with_env("SF_LOGIN_URL", INSTANCE)
        .with_env("SF_STORAGE", "memory")
        .create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(&format!("{INSTANCE}/services/oauth2/token"), token(FIRST, None))
            .with(&format!("{INSTANCE}/services/data"), versions());

        laravel_salesforce::authenticate().await.unwrap();

        http.assert_sent(|request| {
            request.url() == "https://example.my.salesforce.com/services/oauth2/token"
                && request.data()
                    == json!({ "grant_type": "client_credentials", "client_id": KEY, "client_secret": SECRET })
        });
    })
    .await;
}

// The web server flow.

/// Start a sign-in, and return the response and the authorization URL's parameters.
async fn start_sign_in(app: &Application, path: &str) -> (TestResponse, HashMap<String, String>) {
    let response = app.get(path).await;
    response.assert_redirect();
    let location = response.header("location").expect("a redirect").to_owned();
    assert!(
        location.starts_with("https://login.salesforce.com/services/oauth2/authorize?"),
        "{location}"
    );

    (response, query_of(&location))
}

#[laravel::test(app = web_app)]
async fn the_web_server_flow_sends_people_to_salesforce_and_takes_them_back(
    app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            &format!("{LOGIN}/services/oauth2/token"),
            token(FIRST, Some(REFRESH)),
        )
        .with(&format!("{INSTANCE}/services/data"), versions())
        .with(
            &format!("{INSTANCE}/services/data/v62.0/query*"),
            client::response().json(page(vec![account("001A", "Acme")], None)),
        );

    let (start, authorize) =
        start_sign_in(&app, "/salesforce/authenticate?redirect=/accounts").await;
    assert_eq!(authorize["response_type"], "code");
    assert_eq!(authorize["client_id"], KEY);
    assert_eq!(
        authorize["redirect_uri"],
        "http://localhost/salesforce/callback"
    );
    assert_eq!(authorize["scope"], "api refresh_token");
    assert_eq!(authorize["state"].len(), 40);
    assert_eq!(authorize["code_challenge"].len(), 43);
    // Nothing is sent to Salesforce until the callback.
    http.assert_nothing_sent();

    // Salesforce sends the person back. The callback goes where the sign-in said to: the
    // accounts page, which calls the API with the new token.
    let back = app
        .get(format!(
            "/salesforce/callback?code=aPrxYXyxzkuBzbiBRA%3D%3D&state={}",
            authorize["state"]
        ))
        .with_cookies_from(&start)
        .follow_redirects()
        .await;
    back.assert_ok();
    assert_eq!(back.json()[0]["Name"], "Acme");

    let exchange = &http.sent()[0];
    assert_eq!(
        exchange.url(),
        "https://login.salesforce.com/services/oauth2/token"
    );
    assert!(is_form(exchange));
    let form = exchange.data();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "aPrxYXyxzkuBzbiBRA==");
    assert_eq!(form["client_id"], KEY);
    assert_eq!(form["client_secret"], SECRET);
    assert_eq!(form["redirect_uri"], "http://localhost/salesforce/callback");
    let verifier = form["code_verifier"].as_str().unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.encode(ring::digest::digest(
            &ring::digest::SHA256,
            verifier.as_bytes()
        )),
        authorize["code_challenge"]
    );

    // The token is in the session, encrypted.
    let stored = back
        .session("salesforce_token")
        .and_then(Value::as_str)
        .unwrap()
        .to_owned();
    assert!(!stored.contains(FIRST) && !stored.contains(REFRESH));

    // Later requests of the same session use it without signing in again.
    app.get("/accounts")
        .with_cookies_from(&back)
        .await
        .assert_ok();
    app.get("/connected")
        .with_cookies_from(&back)
        .await
        .assert_see("true");
    http.assert_sent_count(4);

    // Another browser isn't signed in.
    app.get("/connected").await.assert_see("false");
    app.get("/accounts").await.assert_unauthorized();

    Ok(())
}

#[laravel::test(app = web_app)]
async fn a_callback_that_doesnt_belong_to_the_session_is_refused(app: Application) {
    let http = client::fake().prevent_stray_requests();

    let (start, authorize) = start_sign_in(&app, "/salesforce/authenticate").await;

    // Another state.
    app.get("/salesforce/callback?code=abc&state=forged")
        .with_cookies_from(&start)
        .await
        .assert_forbidden();
    // The right state in another session.
    app.get(format!(
        "/salesforce/callback?code=abc&state={}",
        authorize["state"]
    ))
    .await
    .assert_forbidden();
    // A cancelled sign-in.
    let (start, authorize) = start_sign_in(&app, "/salesforce/authenticate").await;
    app.get(format!(
        "/salesforce/callback?error=access_denied&error_description=end-user+denied+authorization&state={}",
        authorize["state"]
    ))
    .with_cookies_from(&start)
    .await
    .assert_forbidden();

    http.assert_nothing_sent();
}

#[laravel::test(app = web_app)]
async fn an_inertia_visit_leaves_with_a_full_page_load(app: Application) {
    let response = app
        .get("/salesforce/authenticate")
        .header("x-inertia", "true")
        .await;

    response.assert_status(409);
    assert!(response.header("x-inertia-location").is_some_and(|url| {
        url.starts_with("https://login.salesforce.com/services/oauth2/authorize?")
    }));
}

/// Sign in through the routes, and return the response that carries the session.
async fn sign_in(app: &Application) -> TestResponse {
    let (start, authorize) =
        start_sign_in(app, "/salesforce/authenticate?redirect=/connected").await;
    let back = app
        .get(format!(
            "/salesforce/callback?code=abc&state={}",
            authorize["state"]
        ))
        .with_cookies_from(&start)
        .follow_redirects()
        .await;
    back.assert_see("true");
    back
}

#[laravel::test(app = web_app)]
async fn an_expired_session_is_renewed_with_the_refresh_token(app: Application) {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            &format!("{LOGIN}/services/oauth2/token"),
            |request: &SentRequest| {
                if request.data()["grant_type"] == "refresh_token" {
                    token(SECOND, None)
                } else {
                    token(FIRST, Some(REFRESH))
                }
            },
        )
        .with(&format!("{INSTANCE}/services/data"), versions())
        .with(
            &format!("{INSTANCE}/services/data/v62.0/query*"),
            |request: &SentRequest| {
                if request.has_header("authorization", &format!("Bearer {FIRST}")) {
                    expired()
                } else {
                    client::response().json(page(vec![account("001A", "Acme")], None))
                }
            },
        );

    let session = sign_in(&app).await;
    let accounts = app.get("/accounts").with_cookies_from(&session).await;
    accounts.assert_ok();

    http.assert_sent(|request| {
        request.data()
            == json!({
                "grant_type": "refresh_token",
                "refresh_token": REFRESH,
                "client_id": KEY,
                "client_secret": SECRET,
            })
    });
    http.assert_sent(|request| {
        request.url().contains("/query?")
            && request.has_header("authorization", &format!("Bearer {SECOND}"))
    });

    // The renewed token, with the refresh token it came from, is the one kept.
    let before = http.sent().len();
    app.get("/accounts")
        .with_cookies_from(&accounts)
        .await
        .assert_ok();
    assert_eq!(http.sent().len(), before + 1);
}

#[laravel::test(app = web_app)]
async fn a_refused_refresh_token_ends_the_connection(app: Application) {
    let _http = client::fake()
        .prevent_stray_requests()
        .with(
            &format!("{LOGIN}/services/oauth2/token"),
            |request: &SentRequest| {
                if request.data()["grant_type"] == "refresh_token" {
                    client::response()
                        .status(400)
                        .json(json!({ "error": "invalid_grant", "error_description": "expired access/refresh token" }))
                } else {
                    token(FIRST, Some(REFRESH))
                }
            },
        )
        .with(&format!("{INSTANCE}/services/data"), versions())
        .with(&format!("{INSTANCE}/services/data/v62.0/query*"), expired());

    let session = sign_in(&app).await;
    let accounts = app.get("/accounts").with_cookies_from(&session).await;

    // `Error::SessionExpired` answers 401, and the token is forgotten.
    accounts.assert_unauthorized();
    app.get("/connected")
        .with_cookies_from(&accounts)
        .await
        .assert_see("false");
}

#[laravel::test(app = web_app)]
async fn revoking_revokes_the_refresh_token_and_forgets_the_connection(app: Application) {
    let http = client::fake()
        .prevent_stray_requests()
        .with(
            &format!("{LOGIN}/services/oauth2/token"),
            token(FIRST, Some(REFRESH)),
        )
        .with(&format!("{INSTANCE}/services/data"), versions())
        .with(&format!("{LOGIN}/services/oauth2/revoke"), 200);

    let session = sign_in(&app).await;
    let signed_out = app.get("/sign-out").with_cookies_from(&session).await;
    signed_out.assert_see("signed out");

    http.assert_sent(|request| {
        request.url() == "https://login.salesforce.com/services/oauth2/revoke"
            && is_form(request)
            && request.data() == json!({ "token": REFRESH })
    });
    app.get("/connected")
        .with_cookies_from(&signed_out)
        .await
        .assert_see("false");
}

#[laravel::test(app = web_app)]
async fn session_storage_needs_a_route_with_a_session(app: Application) {
    let _http = client::fake().prevent_stray_requests();

    // An `api` route has no session, so it can't find a token.
    app.get("/api/accounts").await.assert_server_error();

    // Nor can code that runs outside a request, such as a job or a command.
    let error = laravel_salesforce::has_token().await.unwrap_err();
    assert!(matches!(error, Error::NoSession));
    assert!(error.to_string().contains("SF_STORAGE=cache"));
}

#[laravel::test]
async fn the_routes_are_only_added_for_the_web_server_flow() {
    for app in [
        password().create(),
        web().with_env("SF_ROUTES", "false").create(),
    ] {
        app.get("/salesforce/authenticate").await.assert_not_found();
        app.get("/salesforce/callback").await.assert_not_found();
    }

    let moved = web()
        .with_env("SF_CALLBACK_URI", "http://localhost/auth/salesforce/done")
        .with_env("SF_AUTHENTICATE_PATH", "/connect/salesforce")
        .create();
    let response = moved.get("/connect/salesforce").await;
    response
        .assert_redirect_contains("redirect_uri=http%3A%2F%2Flocalhost%2Fauth%2Fsalesforce%2Fdone");
    moved
        .get("/auth/salesforce/done?code=x&state=y")
        .await
        .assert_forbidden();
}

#[laravel::test]
async fn a_wrong_setting_stops_the_application_from_booting() {
    let error = web()
        .with_env("SF_LOGIN_URL", "login.salesforce.com")
        .create()
        .boot()
        .await
        .expect_err("the login URL has no scheme")
        .to_string();
    assert!(
        error.contains("`SF_LOGIN_URL` must be an http or https URL"),
        "{error}"
    );

    // A value that names no flow is refused with the environment's other problems.
    let refused = std::panic::catch_unwind(|| {
        web()
            .with_env("SF_AUTH_METHOD", "UserPasswordSoap")
            .create()
    })
    .expect_err("the SOAP login isn't ported");
    let message = refused
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            refused
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .unwrap_or_default();
    assert!(
        message.contains("`SF_AUTH_METHOD` is set to `UserPasswordSoap`, which is invalid: the SOAP login isn't supported"),
        "{message}"
    );

    // Without credentials the application still starts, so tests and local work need none.
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(SalesforceServiceProvider);
        })
        .create()
        .boot()
        .await
        .expect("missing credentials don't stop the application");
}

// The API.

#[laravel::test(app = password_app)]
async fn a_query_follows_next_records_url_through_every_page(
    _app: Application,
) -> laravel::Result<()> {
    let http = signed_in(vec![
        answer(
            api("query/01gD0000002HU6KIAW-2000"),
            client::response().json(page(vec![account("001C", "Initech")], None)),
        ),
        answer(
            api("queryAll*"),
            client::response().json(page(
                vec![account("001A", "Acme"), account("001B", "Dunder Mifflin")],
                Some("/services/data/v62.0/query/01gD0000002HU6KIAW-2000"),
            )),
        ),
    ]);

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Account {
        name: String,
    }

    let accounts: Vec<Account> = laravel_salesforce::query_all("SELECT Name FROM Account")
        .batch_size(200)
        .get()
        .await?;

    assert_eq!(
        accounts
            .iter()
            .map(|account| account.name.as_str())
            .collect::<Vec<_>>(),
        ["Acme", "Dunder Mifflin", "Initech"]
    );
    http.assert_sent(|request| {
        request
            .url()
            .starts_with(&api("queryAll?q=SELECT+Name+FROM+Account"))
            && request.header("sforce-query-options") == Some("batchSize=200")
    });
    http.assert_sent(|request| {
        request.url() == api("query/01gD0000002HU6KIAW-2000")
            && request.header("sforce-query-options") == Some("batchSize=200")
    });

    // The first page alone, and Forrest's `next`.
    let first = laravel_salesforce::query_all("SELECT Name FROM Account").await?;
    assert_eq!(first.records.len(), 2);
    let next = laravel_salesforce::next(first.next_records_url.as_deref().unwrap()).await?;
    assert!(next.done);

    Ok(())
}

#[laravel::test(app = password_app)]
async fn records_are_created_read_updated_upserted_and_deleted(
    _app: Application,
) -> laravel::Result<()> {
    let http = signed_in(vec![
        answer(
            api("sobjects/Account/001A?fields=Name%2CPhone"),
            client::response().json(json!({ "attributes": { "type": "Account" }, "Name": "Acme", "Phone": "555" })),
        ),
        answer(
            api("sobjects/Account/001MISSING*"),
            client::response().status(404).json(json!([{ "errorCode": "NOT_FOUND", "message": "The requested resource does not exist" }])),
        ),
        answer(
            api("sobjects/Account/External_Id__c/NEW%2F1"),
            client::response().status(201).json(json!({ "id": "001N", "success": true, "errors": [], "created": true })),
        ),
        answer(
            api("sobjects/Account/External_Id__c/OLD-1"),
            client::response().json(json!({ "id": "001O", "success": true, "errors": [], "created": false })),
        ),
        answer(
            api("sobjects/Account/External_Id__c/TWICE"),
            client::response().status(300).json(json!(["/services/data/v62.0/sobjects/Account/001X", "/services/data/v62.0/sobjects/Account/001Y"])),
        ),
        answer(
            api("sobjects/Account/describe"),
            client::response().json(json!({ "name": "Account", "fields": [{ "name": "Id" }] })),
        ),
        answer(
            api("sobjects/Account/001A"),
            |request: &SentRequest| match *request.method() {
                Method::PATCH | Method::DELETE => client::response().status(204),
                _ => client::response().status(405),
            },
        ),
        answer(
            api("sobjects/Account"),
            client::response().status(201).json(json!({ "id": "001A", "success": true, "errors": [] })),
        ),
        answer(
            api("sobjects/Lead"),
            client::response().status(400).json(json!([{ "message": "Required fields are missing: [LastName]", "errorCode": "REQUIRED_FIELD_MISSING", "fields": ["LastName"] }])),
        ),
    ]);
    let accounts = laravel_salesforce::sobject("Account");

    let id = accounts
        .create_with(json!({ "Name": "Acme" }), [("Sforce-Auto-Assign", "false")])
        .await?;
    assert_eq!(id, "001A");
    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.url() == api("sobjects/Account")
            && request.header("content-type") == Some("application/json")
            && request.header("sforce-auto-assign") == Some("false")
            && request.data() == json!({ "Name": "Acme" })
    });

    accounts.update("001A", json!({ "Phone": "555" })).await?;
    http.assert_sent(|request| {
        request.method() == Method::PATCH
            && request.url() == api("sobjects/Account/001A")
            && request.data() == json!({ "Phone": "555" })
    });

    let found = accounts.find("001A").fields(["Name", "Phone"]).await?;
    assert_eq!(found.unwrap()["Phone"], "555");
    assert_eq!(accounts.find("001MISSING").await?, None);

    let created = accounts
        .upsert("External_Id__c", "NEW/1", json!({ "Name": "New" }))
        .await?;
    assert_eq!((created.id.as_str(), created.created), ("001N", true));
    let updated = accounts
        .upsert("External_Id__c", "OLD-1", json!({ "Name": "Old" }))
        .await?;
    assert_eq!((updated.id.as_str(), updated.created), ("001O", false));
    let twice = accounts
        .upsert("External_Id__c", "TWICE", json!({ "Name": "?" }))
        .await
        .unwrap_err();
    assert!(matches!(&twice, Error::MultipleMatches { matches } if matches.len() == 2));

    assert_eq!(accounts.describe().await?["name"], "Account");

    accounts.delete("001A").await?;
    http.assert_sent(|request| {
        request.method() == Method::DELETE && request.url() == api("sobjects/Account/001A")
    });

    let refused = laravel_salesforce::sobject("Lead")
        .create(json!({ "Company": "Acme" }))
        .await
        .unwrap_err();
    assert!(refused.has_code("REQUIRED_FIELD_MISSING"));
    assert_eq!(refused.api_errors()[0].fields, ["LastName"]);
    assert_eq!(
        refused.to_string(),
        "Salesforce answered HTTP 400: REQUIRED_FIELD_MISSING: Required fields are missing: [LastName] (LastName)"
    );

    Ok(())
}

#[laravel::test(app = password_app)]
async fn errors_carry_salesforces_codes(_app: Application) {
    let _http = signed_in(vec![answer(
        api("query*"),
        client::response().status(400).json(json!([{ "message": "\nSELECT Id FORM Account\n          ^\nERROR at Row:1:Column:11\nunexpected token: FORM", "errorCode": "MALFORMED_QUERY" }])),
    )]);

    let error = laravel_salesforce::query("SELECT Id FORM Account")
        .await
        .unwrap_err();

    assert!(error.has_code("MALFORMED_QUERY"));
    assert_eq!(error.status(), Some(400));
    assert!(error.to_string().contains("unexpected token: FORM"));
}

#[laravel::test(app = password_app)]
async fn composite_and_batch_requests_are_sent_as_salesforce_documents_them(
    _app: Application,
) -> laravel::Result<()> {
    let http = signed_in(vec![
        answer(
            api("composite/batch"),
            client::response().json(json!({ "hasErrors": true, "results": [
                { "statusCode": 204, "result": null },
                { "statusCode": 404, "result": [{ "errorCode": "NOT_FOUND", "message": "The requested resource does not exist" }] },
            ] })),
        ),
        answer(
            api("composite/sobjects"),
            client::response().json(json!([
                { "id": "003A", "success": true, "errors": [] },
                { "success": false, "errors": [{ "statusCode": "REQUIRED_FIELD_MISSING", "message": "Required fields are missing: [LastName]", "fields": ["LastName"] }] },
            ])),
        ),
        answer(
            api("composite"),
            client::response().json(json!({ "compositeResponse": [
                { "body": { "id": "001R", "success": true, "errors": [] }, "httpHeaders": { "Location": "/services/data/v62.0/sobjects/Account/001R" }, "httpStatusCode": 201, "referenceId": "NewAccount" },
                { "body": { "Name": "Acme" }, "httpHeaders": {}, "httpStatusCode": 200, "referenceId": "Saved" },
            ] })),
        ),
    ]);

    let composite = laravel_salesforce::composite()
        .all_or_none(true)
        .post("NewAccount", "sobjects/Account", json!({ "Name": "Acme" }))
        .get("Saved", "sobjects/Account/@{NewAccount.id}?fields=Name")
        .await?;
    assert!(composite.is_successful());
    assert_eq!(composite.get("NewAccount").unwrap().body["id"], "001R");
    http.assert_sent(|request| {
        request.url() == api("composite")
            && request.data()
                == json!({
                    "allOrNone": true,
                    "compositeRequest": [
                        { "method": "POST", "url": "/services/data/v62.0/sobjects/Account", "referenceId": "NewAccount", "body": { "Name": "Acme" } },
                        { "method": "GET", "url": "/services/data/v62.0/sobjects/Account/@{NewAccount.id}?fields=Name", "referenceId": "Saved" },
                    ],
                })
    });

    let batch = laravel_salesforce::batch()
        .halt_on_error(false)
        .patch("sobjects/Account/001R", json!({ "Name": "Acme Inc." }))
        .get("sobjects/Account/001GONE")
        .await?;
    assert!(batch.has_errors);
    assert_eq!(batch.results[1].errors()[0].error_code, "NOT_FOUND");
    http.assert_sent(|request| {
        request.url() == api("composite/batch")
            && request.data()
                == json!({
                    "haltOnError": false,
                    "batchRequests": [
                        { "method": "PATCH", "url": "v62.0/sobjects/Account/001R", "richInput": { "Name": "Acme Inc." } },
                        { "method": "GET", "url": "v62.0/sobjects/Account/001GONE" },
                    ],
                })
    });

    let results = laravel_salesforce::sobject("Contact")
        .create_many(
            [
                json!({ "LastName": "Scott" }),
                json!({ "FirstName": "Jim" }),
            ],
            false,
        )
        .await?;
    assert_eq!(results[0].id.as_deref(), Some("003A"));
    assert!(!results[1].success);
    assert_eq!(results[1].errors[0].error_code, "REQUIRED_FIELD_MISSING");
    assert_eq!(results[1].errors[0].fields, ["LastName"]);
    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.url() == api("composite/sobjects")
            && request.data()
                == json!({
                    "allOrNone": false,
                    "records": [
                        { "attributes": { "type": "Contact" }, "LastName": "Scott" },
                        { "attributes": { "type": "Contact" }, "FirstName": "Jim" },
                    ],
                })
    });

    let too_many = laravel_salesforce::batch();
    let too_many = (0..26).fold(too_many, |batch, n| {
        batch.get(format!("sobjects/Account/{n}"))
    });
    assert!(matches!(
        too_many.await,
        Err(Error::TooManySubrequests {
            kind: "batch",
            limit: 25,
            count: 26
        })
    ));

    Ok(())
}

#[laravel::test(app = password_app)]
async fn search_identity_resources_and_any_other_request(_app: Application) -> laravel::Result<()> {
    let http = signed_in(vec![
        answer(
            api("search*"),
            client::response().json(json!({ "searchRecords": [account("001A", "Acme")] })),
        ),
        answer(
            IDENTITY,
            client::response().json(json!({ "user_id": "005x00000012Q9P", "organization_id": "00Dx0000000BV7z", "username": "integration@example.com" })),
        ),
        answer(
            api("theme"),
            client::response().json(json!({ "themeItems": [] })),
        ),
        answer(
            format!("{INSTANCE}/services/data/v62.0"),
            client::response().json(json!({ "sobjects": "/services/data/v62.0/sobjects", "theme": "/services/data/v62.0/theme" })),
        ),
        answer(
            format!("{INSTANCE}/services/apexrest/orders*"),
            client::response().status(201).json(json!({ "number": "A-1" })),
        ),
        answer(
            api("sobjects/Account/listviews"),
            client::response().header("Sforce-Limit-Info", "api-usage=18/15000").json(json!({ "listviews": [] })),
        ),
    ]);

    let found =
        laravel_salesforce::search("FIND {Acme} IN NAME FIELDS RETURNING Account(Id, Name)")
            .await?;
    assert_eq!(found[0]["Name"], "Acme");
    http.assert_sent(|request| {
        query_of(request.url()).get("q").map(String::as_str)
            == Some("FIND {Acme} IN NAME FIELDS RETURNING Account(Id, Name)")
    });

    let identity = laravel_salesforce::identity().await?;
    assert_eq!(identity["username"], "integration@example.com");
    http.assert_sent(|request| {
        request.url() == IDENTITY && request.has_header("authorization", &format!("Bearer {FIRST}"))
    });

    let resources = laravel_salesforce::resources().await?;
    assert_eq!(resources["theme"], "/services/data/v62.0/theme");
    let theme: Value = laravel_salesforce::resource("theme", "").await?.json()?;
    assert_eq!(theme["themeItems"], json!([]));

    let order: Value = laravel_salesforce::custom("/orders")
        .method(Method::POST)
        .query([("source", "web")])
        .json(json!({ "sku": "X1" }))
        .await?
        .json()?;
    assert_eq!(order["number"], "A-1");
    http.assert_sent(|request| {
        request.method() == Method::POST
            && request.url() == format!("{INSTANCE}/services/apexrest/orders?source=web")
            && request.data() == json!({ "sku": "X1" })
    });

    let listviews = laravel_salesforce::get("sobjects/Account/listviews").await?;
    assert_eq!(listviews.status(), 200);
    assert_eq!(listviews.api_usage(), Some((18, 15000)));

    Ok(())
}

#[laravel::test(app = password_app)]
async fn an_unreachable_salesforce_is_a_502(_app: Application) {
    let _http = client::fake().prevent_stray_requests().with(
        &format!("{LOGIN}/services/oauth2/token"),
        client::failed_connection(),
    );

    let error = laravel_salesforce::limits().await.unwrap_err();

    assert!(
        matches!(&error, Error::Unreachable { url, .. } if url == "https://login.salesforce.com/services/oauth2/token"),
        "{error}"
    );
}

#[laravel::test]
async fn a_client_of_its_own_keeps_its_token_in_memory() {
    let app = password().create();

    app.scope(async || {
        let http = client::fake()
            .prevent_stray_requests()
            .with(
                "https://test.salesforce.com/services/oauth2/token",
                token(SECOND, None),
            )
            .with(&format!("{INSTANCE}/services/data/v61.0/limits"), json!({}));

        let mut config = SalesforceConfig::default();
        config.auth_method = AuthMethod::UserPassword;
        config.consumer_key = Some("europe-key".to_owned());
        config.consumer_secret = Some("europe-secret".to_owned());
        config.login_url = "https://test.salesforce.com".to_owned();
        config.username = Some("ops@europe.example.com".to_owned());
        config.password = Some("pass".to_owned());
        config.storage = TokenStorage::Memory;
        config.api_version = Some("v61.0".to_owned());
        let europe = Salesforce::new(config);

        europe.limits().await.unwrap();
        europe.limits().await.unwrap();

        http.assert_sent(|request| {
            request.data()["client_id"] == "europe-key"
                && request.data()["username"] == "ops@europe.example.com"
        });
        http.assert_sent_count(3);
        assert!(europe.has_token().await.unwrap());
        // The application's own client has signed in nowhere.
        assert!(!laravel_salesforce::has_token().await.unwrap());
    })
    .await;
}
