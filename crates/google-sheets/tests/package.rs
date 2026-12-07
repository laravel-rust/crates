//! The client inside a booted application: every kind of credentials, tokens kept and
//! refreshed, retries, the requests each operation sends as Google's API documents them, and
//! Google's answers and errors. Google is faked with the HTTP client's fake.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::auth::social;
use laravel::event::Event;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Method;
use laravel::http::client::{self, FakeResponse, Request as SentRequest};
use laravel::stream::StreamExt;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel_google_sheets_api::{
    self as sheets, AccessToken, Error, InsertDataOption, MajorDimension, Row, Sheets,
    SheetsConfig, SheetsServiceProvider, TokenRefreshed, ValueInputOption, ValueRenderOption,
};
use ring::signature::{KeyPair, RSA_PKCS1_2048_8192_SHA256, RsaKeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The test key, which the service account's JSON key is made from when the tests run.
const KEY_PEM: &str = include_str!("keys/test-key.pem");
const CLIENT_EMAIL: &str = "sheets-tests@example.test";
const KEY_ID: &str = "test-key-1";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const SHEETS: &str = "https://sheets.googleapis.com/v4/spreadsheets";
const ID: &str = "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms";
const SCOPES: &str =
    "https://www.googleapis.com/auth/spreadsheets https://www.googleapis.com/auth/drive";

/// The access tokens the `TokenRefreshed` listener saw.
static REFRESHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

// Google's answers.

fn token(access: &str) -> FakeResponse {
    client::response().json(json!({
        "access_token": access,
        "expires_in": 3599,
        "token_type": "Bearer",
    }))
}

fn values(range: &str, rows: Value) -> Value {
    json!({ "range": range, "majorDimension": "ROWS", "values": rows })
}

fn members() -> Value {
    values(
        "'Sheet 1'!A1:Z1000",
        json!([
            ["id", "name", "mail"],
            ["1", "name1", "mail1"],
            ["2", "name2"]
        ]),
    )
}

fn google_error(code: u16, status: &str, message: &str) -> FakeResponse {
    client::response()
        .status(code)
        .json(json!({ "error": { "code": code, "message": message, "status": status } }))
}

fn rate_limited() -> FakeResponse {
    client::response().status(429).json(json!({
        "error": {
            "code": 429,
            "message": "Quota exceeded for quota metric 'Read requests' and limit 'Read requests per minute per user' of service 'sheets.googleapis.com'.",
            "status": "RESOURCE_EXHAUSTED",
            "details": [{
                "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                "reason": "RATE_LIMIT_EXCEEDED",
                "domain": "googleapis.com",
            }]
        }
    }))
}

// Reading what was sent.

fn form(request: &SentRequest) -> HashMap<String, String> {
    url::form_urlencoded::parse(request.body())
        .into_owned()
        .collect()
}

fn query(request: &SentRequest) -> Vec<(String, String)> {
    url::Url::parse(request.url())
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn query_value(request: &SentRequest, name: &str) -> Option<String> {
    query(request)
        .into_iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// The path of a request, as sent: percent-encoded.
fn path(request: &SentRequest) -> String {
    url::Url::parse(request.url()).unwrap().path().to_owned()
}

fn is_token_request(request: &SentRequest) -> bool {
    request.url().starts_with(TOKEN_URL)
}

fn to_sheets(sent: &[SentRequest]) -> Vec<&SentRequest> {
    sent.iter()
        .filter(|request| request.url().contains("sheets.googleapis.com"))
        .collect()
}

/// The directory of the applications that sign in as the service account, made when the tests
/// run, under Cargo's directory for the tests' files: it holds the service account's JSON key
/// where the README puts it, `storage/app/google-service-account.json`. The key is made from the
/// test key and made-up values, as Google Cloud's console writes one, so that no file of the
/// crate is a service account's key.
fn service_account_directory() -> &'static Path {
    static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
    DIRECTORY.get_or_init(|| {
        let key = json!({
            "type": "service_account",
            "project_id": "example-test",
            "private_key_id": KEY_ID,
            "private_key": KEY_PEM,
            "client_email": CLIENT_EMAIL,
            "client_id": "test-client",
            "token_uri": TOKEN_URL,
        });
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laravel-google-sheets-api");
        let storage = directory.join("storage").join("app");
        std::fs::create_dir_all(&storage).expect("the application's directory is made");
        std::fs::write(storage.join("google-service-account.json"), key.to_string())
            .expect("the service account's key is written");
        directory
    })
}

/// The header and the claims of an assertion, after checking its signature with the test
/// service account's public key.
fn verified(assertion: &str) -> (Value, Value) {
    let body: String = KEY_PEM
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let pair = RsaKeyPair::from_pkcs8(&STANDARD.decode(body).unwrap()).unwrap();

    let (signing_input, signature) = assertion.rsplit_once('.').unwrap();
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, pair.public_key().as_ref())
        .verify(
            signing_input.as_bytes(),
            &URL_SAFE_NO_PAD.decode(signature).unwrap(),
        )
        .expect("the assertion's signature verifies with the service account's public key");

    let part = |index: usize| -> Value {
        let encoded = signing_input.split('.').nth(index).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).unwrap()).unwrap()
    };
    (part(0), part(1))
}

// The applications.

fn base() -> ApplicationBuilder {
    base_in(Path::new(env!("CARGO_MANIFEST_DIR")))
}

fn base_in(directory: &Path) -> ApplicationBuilder {
    Application::configure()
        .for_testing(directory)
        .with_providers(|providers| {
            providers.add(SheetsServiceProvider);
        })
        .with_config(|config, _| {
            // Retries wait a millisecond, so that the tests don't wait for Google's seconds.
            config.section_mut::<SheetsConfig>().retry_delay = Duration::from_millis(1).into();
        })
        .with_events(|events, _| {
            events.listen(async |event: Event<TokenRefreshed>| {
                REFRESHED
                    .lock()
                    .unwrap()
                    .push(event.token.access_token().to_owned());
            });
        })
}

fn service_account() -> ApplicationBuilder {
    // A relative path, taken from the application's directory.
    base_in(service_account_directory())
        .with_env("GOOGLE_SERVICE_ENABLED", "true")
        .with_env(
            "GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION",
            "storage/app/google-service-account.json",
        )
}

fn service_account_app() -> Application {
    service_account().create()
}

fn two_retries_app() -> Application {
    service_account().with_env("GOOGLE_RETRIES", "2").create()
}

fn oauth_app() -> Application {
    base()
        .with_env("GOOGLE_CLIENT_ID", "test-client-id")
        .with_env("GOOGLE_CLIENT_SECRET", "test-client-secret")
        .create()
}

fn api_key_app() -> Application {
    base()
        .with_env("GOOGLE_DEVELOPER_KEY", "test-developer-key")
        .create()
}

fn no_credentials_app() -> Application {
    base().create()
}

fn metadata_app() -> Application {
    base()
        .with_env("GOOGLE_SERVICE_ENABLED", "true")
        .with_env("CLOUDSDK_CONFIG", "/nonexistent/gcloud")
        .with_env("GCE_METADATA_HOST", "metadata.test")
        .with_env("GOOGLE_SCOPES", "spreadsheets.readonly")
        .create()
}

fn application_default_app() -> Application {
    base()
        .with_env("GOOGLE_SERVICE_ENABLED", "true")
        .with_env(
            "GOOGLE_APPLICATION_CREDENTIALS",
            "tests/keys/authorized-user.json",
        )
        .create()
}

// Service accounts.

#[laravel::test(app = service_account_app)]
async fn a_service_account_signs_in_with_a_signed_assertion_and_reads_values(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-service-account-token"))
        .with("sheets.googleapis.com/*", members());

    let rows = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2], [json!("2"), json!("name2")]);

    let sent = http.sent();
    let token_request = sent
        .iter()
        .find(|request| is_token_request(request))
        .unwrap();
    assert_eq!(token_request.method(), Method::POST);
    assert!(
        token_request
            .header("content-type")
            .unwrap()
            .starts_with("application/x-www-form-urlencoded")
    );
    let form = form(token_request);
    assert_eq!(
        form["grant_type"],
        "urn:ietf:params:oauth:grant-type:jwt-bearer"
    );

    let (header, claims) = verified(&form["assertion"]);
    assert_eq!(header["alg"], "RS256");
    assert_eq!(header["kid"], KEY_ID);
    assert_eq!(claims["iss"], CLIENT_EMAIL);
    assert_eq!(claims["aud"], TOKEN_URL);
    assert_eq!(claims["scope"], SCOPES);
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        3600
    );
    assert!(claims.get("sub").is_none());

    let read = to_sheets(&sent)[0];
    assert_eq!(read.method(), Method::GET);
    assert_eq!(
        path(read),
        format!("/v4/spreadsheets/{ID}/values/%27Sheet%201%27")
    );
    assert!(read.has_header("authorization", "Bearer test-access-service-account-token"));
    assert!(query(read).is_empty());
}

#[laravel::test(app = service_account_app)]
async fn the_token_is_kept_in_the_cache_until_it_expires(app: Application) {
    let http = client::fake()
        .with(
            TOKEN_URL,
            client::sequence()
                .push(token("test-access-first"))
                .push(token("test-access-second")),
        )
        .with("sheets.googleapis.com/*", members());

    let sheet = sheets::spreadsheet(ID).sheet("Sheet 1");
    sheet.all().await.unwrap();
    sheet.first().await.unwrap();

    // A client of its own, with nothing in its memory, finds the token in the cache.
    let config = sheets::client().unwrap().config().unwrap().clone();
    Sheets::new(config)
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| is_token_request(request))
            .count(),
        1
    );

    // Thirty seconds before it expires, the token counts as expired.
    app.travel(3570.seconds());
    sheet.all().await.unwrap();

    let sent = http.sent();
    assert_eq!(
        sent.iter()
            .filter(|request| is_token_request(request))
            .count(),
        2
    );
    assert!(
        sent.last()
            .unwrap()
            .has_header("authorization", "Bearer test-access-second")
    );
}

#[laravel::test(app = service_account_app)]
async fn calls_that_need_a_token_at_once_share_one_request(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-shared"))
        .with("sheets.googleapis.com/*", members());

    let results: Vec<_> = laravel::stream::iter(0..6)
        .map(|_| async { sheets::spreadsheet(ID).sheet("Sheet 1").all().await })
        .buffer_unordered(6)
        .collect()
        .await;

    assert!(results.iter().all(Result::is_ok));
    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| is_token_request(request))
            .count(),
        1
    );
}

#[laravel::test(app = service_account_app)]
async fn a_service_account_acts_as_a_user_through_domain_wide_delegation(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-delegated"))
        .with("sheets.googleapis.com/*", members());

    sheets::with_subject("someone@example.com")
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    let (_, claims) = verified(
        &form(
            sent.iter()
                .find(|request| is_token_request(request))
                .unwrap(),
        )["assertion"],
    );
    assert_eq!(claims["sub"], "someone@example.com");
    assert_eq!(claims["iss"], CLIENT_EMAIL);
}

#[laravel::test(app = service_account_app)]
async fn a_refused_assertion_fails_with_googles_oauth_error(_app: Application) {
    let http = client::fake().with(
        TOKEN_URL,
        client::response().status(400).json(json!({
            "error": "invalid_grant",
            "error_description": "Invalid JWT Signature.",
        })),
    );

    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert_eq!(
        error,
        Error::Authentication {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: Some("Invalid JWT Signature.".to_owned()),
        }
    );
    // A refusal isn't retried, and no API request is sent without a token.
    http.assert_sent_count(1);
}

#[laravel::test(app = service_account_app)]
async fn a_401_gets_a_new_token_and_sends_again_once(_app: Application) {
    let http = client::fake()
        .with(
            TOKEN_URL,
            client::sequence()
                .push(token("test-access-revoked"))
                .push(token("test-access-fresh")),
        )
        .with(
            "sheets.googleapis.com/*",
            client::sequence()
                .push(google_error(
                    401,
                    "UNAUTHENTICATED",
                    "Request had invalid authentication credentials.",
                ))
                .push(members()),
        );

    sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    let reads = to_sheets(&sent);
    assert_eq!(reads.len(), 2);
    assert!(reads[0].has_header("authorization", "Bearer test-access-revoked"));
    assert!(reads[1].has_header("authorization", "Bearer test-access-fresh"));
}

// Google's application default credentials.

#[laravel::test(app = metadata_app)]
async fn on_google_cloud_the_metadata_server_issues_the_token(_app: Application) {
    let http = client::fake()
        .with(
            "metadata.test/*",
            client::response().json(json!({
                "access_token": "test-access-metadata",
                "expires_in": 3599,
                "token_type": "Bearer",
            })),
        )
        .with("sheets.googleapis.com/*", members());

    sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    let metadata = &sent[0];
    assert_eq!(
        metadata.url().split('?').next().unwrap(),
        "http://metadata.test/computeMetadata/v1/instance/service-accounts/default/token"
    );
    assert!(metadata.has_header("metadata-flavor", "Google"));
    assert_eq!(
        query_value(metadata, "scopes").as_deref(),
        Some("https://www.googleapis.com/auth/spreadsheets.readonly")
    );
    assert!(sent[1].has_header("authorization", "Bearer test-access-metadata"));
}

#[laravel::test(app = application_default_app)]
async fn application_default_credentials_of_a_user_refresh_their_token(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-adc-user"))
        .with("sheets.googleapis.com/*", members());

    sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    let form = form(&sent[0]);
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "test-adc-refresh-token");
    assert_eq!(form["client_id"], "test-adc-client-id");
    assert_eq!(form["client_secret"], "test-adc-client-secret");
    assert!(sent[1].has_header("authorization", "Bearer test-access-adc-user"));
}

// API keys, and no credentials.

#[laravel::test(app = api_key_app)]
async fn an_api_key_is_sent_as_the_key_parameter(_app: Application) {
    let http = client::fake().with("sheets.googleapis.com/*", members());

    sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .range("A1:C3")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        query_value(&sent[0], "key").as_deref(),
        Some("test-developer-key")
    );
    assert!(sent[0].header("authorization").is_none());
    assert_eq!(sheets::access_token().await.unwrap(), None);
}

#[laravel::test(app = no_credentials_app)]
async fn without_credentials_nothing_is_sent(_app: Application) {
    let http = client::fake();

    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert!(
        matches!(error, Error::MissingCredentials(ref message) if message.contains("GOOGLE_SERVICE_ENABLED"))
    );
    http.assert_nothing_sent();
}

// Users' tokens.

#[laravel::test(app = oauth_app)]
async fn a_users_valid_token_is_sent_as_it_is(_app: Application) {
    let http = client::fake().with("sheets.googleapis.com/*", members());

    let token = AccessToken::new("test-access-user-valid")
        .with_refresh_token("test-refresh-user-refresh")
        .with_expires_in(3599);
    sheets::with_token(token)
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].has_header("authorization", "Bearer test-access-user-valid"));
}

#[laravel::test(app = oauth_app)]
async fn an_expired_users_token_is_refreshed_and_given_to_the_callback_and_the_event(
    _app: Application,
) {
    let http = client::fake()
        .with(
            TOKEN_URL,
            client::response().json(json!({
                "access_token": "test-access-user-refreshed",
                "expires_in": 3599,
                "scope": SCOPES,
                "token_type": "Bearer",
            })),
        )
        .with("sheets.googleapis.com/*", members());

    let expired = AccessToken::new("test-access-user-expired")
        .with_refresh_token("test-refresh-user-refresh-a")
        .with_created(
            Timestamp::from_second(laravel::now().timestamp().as_second() - 7200).unwrap(),
        )
        .with_expires_in(3599);
    assert!(expired.is_expired());

    let stored: Arc<Mutex<Option<AccessToken>>> = Arc::default();
    let keeper = Arc::clone(&stored);
    let client = sheets::with_token(expired.clone()).on_refresh(move |token| {
        let keeper = Arc::clone(&keeper);
        async move {
            *keeper.lock().unwrap() = Some(token);
            Ok(())
        }
    });

    client.spreadsheet(ID).sheet("Sheet 1").all().await.unwrap();

    let sent = http.sent();
    let form = form(&sent[0]);
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "test-refresh-user-refresh-a");
    assert_eq!(form["client_id"], "test-client-id");
    assert_eq!(form["client_secret"], "test-client-secret");
    assert!(sent[1].has_header("authorization", "Bearer test-access-user-refreshed"));

    // The new token keeps the refresh token, which Google didn't send again.
    let new = stored
        .lock()
        .unwrap()
        .clone()
        .expect("the callback got the token");
    assert_eq!(new.access_token(), "test-access-user-refreshed");
    assert_eq!(new.refresh_token(), Some("test-refresh-user-refresh-a"));
    assert!(!new.is_expired());
    assert!(
        REFRESHED
            .lock()
            .unwrap()
            .contains(&"test-access-user-refreshed".to_owned())
    );
    assert_eq!(
        client.access_token().await.unwrap().unwrap().access_token(),
        "test-access-user-refreshed"
    );

    // The application hasn't stored the new token yet: the same expired one finds the
    // refreshed token in the cache, and gives it to the callback, without refreshing again.
    let again: Arc<Mutex<Option<AccessToken>>> = Arc::default();
    let keeper = Arc::clone(&again);
    sheets::with_token(expired)
        .on_refresh(move |token| {
            let keeper = Arc::clone(&keeper);
            async move {
                *keeper.lock().unwrap() = Some(token);
                Ok(())
            }
        })
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();
    let sent = http.sent();
    assert_eq!(
        sent.iter()
            .filter(|request| is_token_request(request))
            .count(),
        1
    );
    assert!(
        sent.last()
            .unwrap()
            .has_header("authorization", "Bearer test-access-user-refreshed")
    );
    assert_eq!(
        again
            .lock()
            .unwrap()
            .as_ref()
            .map(AccessToken::access_token),
        Some("test-access-user-refreshed")
    );
    // Only the refresh dispatched the event.
    assert_eq!(
        REFRESHED
            .lock()
            .unwrap()
            .iter()
            .filter(|token| *token == "test-access-user-refreshed")
            .count(),
        1
    );
}

#[laravel::test(app = oauth_app)]
async fn a_users_token_google_refuses_is_refreshed_once(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-user-renewed"))
        .with(
            "sheets.googleapis.com/*",
            client::sequence()
                .push(google_error(
                    401,
                    "UNAUTHENTICATED",
                    "Request had invalid authentication credentials.",
                ))
                .push(members()),
        );

    let token = AccessToken::new("test-access-user-revoked")
        .with_refresh_token("test-refresh-user-refresh-b")
        .with_expires_in(3599);
    sheets::with_token(token)
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    let sent = http.sent();
    assert_eq!(sent.len(), 3);
    assert!(sent[0].has_header("authorization", "Bearer test-access-user-revoked"));
    assert!(is_token_request(&sent[1]));
    assert!(sent[2].has_header("authorization", "Bearer test-access-user-renewed"));
}

#[laravel::test(app = oauth_app)]
async fn a_revoked_refresh_token_fails_with_googles_error(_app: Application) {
    let _http = client::fake().with(
        TOKEN_URL,
        client::response().status(400).json(json!({
            "error": "invalid_grant",
            "error_description": "Token has been expired or revoked.",
        })),
    );

    let token = AccessToken::new("test-access-user-old")
        .with_refresh_token("test-refresh-user-refresh-revoked");
    let error = sheets::with_token(token)
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        Error::Authentication { ref error, ref description, .. }
            if error == "invalid_grant" && description.as_deref() == Some("Token has been expired or revoked.")
    ));
}

#[laravel::test(app = oauth_app)]
async fn a_token_without_a_refresh_token_is_sent_and_googles_401_is_the_error(_app: Application) {
    let http = client::fake().with(
        "sheets.googleapis.com/*",
        google_error(
            401,
            "UNAUTHENTICATED",
            "Request had invalid authentication credentials.",
        ),
    );

    let error = sheets::with_token("test-access-bare")
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert_eq!(error.status(), Some(401));
    http.assert_sent_count(1);
}

#[laravel::test(app = oauth_app)]
async fn a_social_login_token_is_a_users_token(_app: Application) {
    let http = client::fake().with("sheets.googleapis.com/*", members());

    let token = social::Token {
        access: "test-access-from-social-login".to_owned(),
        refresh: Some("test-refresh-social-refresh".to_owned()),
        expires_at: Some(laravel::now().timestamp() + 1.hour()),
        scopes: vec!["https://www.googleapis.com/auth/spreadsheets".to_owned()],
    };
    sheets::with_token(&token)
        .spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    assert!(http.sent()[0].has_header("authorization", "Bearer test-access-from-social-login"));
}

// Retries.

#[laravel::test(app = service_account_app)]
async fn a_429_and_a_503_are_retried_and_then_the_read_succeeds(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-retry"))
        .with(
            "sheets.googleapis.com/*",
            client::sequence()
                .push(rate_limited())
                .push(google_error(
                    503,
                    "UNAVAILABLE",
                    "The service is currently unavailable.",
                ))
                .push(members()),
        );

    let rows = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap();

    assert_eq!(rows.len(), 3);
    assert_eq!(to_sheets(&http.sent()).len(), 3);
}

#[laravel::test(app = two_retries_app)]
async fn retries_stop_after_the_configured_number_with_googles_error(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-retry-limit"))
        .with("sheets.googleapis.com/*", rate_limited());

    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert!(error.is_rate_limited());
    let google = error.google().unwrap();
    assert_eq!(google.code, 429);
    assert_eq!(google.status.as_deref(), Some("RESOURCE_EXHAUSTED"));
    assert_eq!(google.reason.as_deref(), Some("RATE_LIMIT_EXCEEDED"));
    assert!(error.to_string().contains("Quota exceeded"));
    // The first attempt and two retries.
    assert_eq!(to_sheets(&http.sent()).len(), 3);
}

#[laravel::test(app = service_account_app)]
async fn an_error_google_doesnt_ask_to_retry_isnt_retried(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-no-retry"))
        .with(
            "sheets.googleapis.com/*",
            google_error(
                403,
                "PERMISSION_DENIED",
                "The caller does not have permission",
            ),
        );

    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert!(error.is_permission_denied());
    assert_eq!(
        error.to_string(),
        "Google answered HTTP 403 PERMISSION_DENIED: The caller does not have permission"
    );
    assert_eq!(to_sheets(&http.sent()).len(), 1);
}

#[laravel::test(app = service_account_app)]
async fn a_retry_after_longer_than_the_longest_wait_ends_the_retries(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-retry-after"))
        .with(
            "sheets.googleapis.com/*",
            google_error(503, "UNAVAILABLE", "Try later.").header("retry-after", "3600"),
        );

    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert_eq!(error.status(), Some(503));
    assert_eq!(to_sheets(&http.sent()).len(), 1);
}

#[laravel::test(app = two_retries_app)]
async fn a_lost_connection_is_retried_and_then_fails_without_the_query_string(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-unreachable"))
        .with("sheets.googleapis.com/*", client::failed_connection());

    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .value_render_option(ValueRenderOption::Formula)
        .all()
        .await
        .unwrap_err();

    assert!(
        matches!(error, Error::Unreachable { ref url, .. } if url == &format!("{SHEETS}/{ID}/values/%27Sheet%201%27"))
    );
    assert_eq!(to_sheets(&http.sent()).len(), 3);
}

#[laravel::test(app = service_account_app)]
async fn drives_rate_limit_403_is_retried(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-drive"))
        .with(
            "www.googleapis.com/drive/v3/files*",
            client::sequence()
                .push(client::response().status(403).json(json!({
                    "error": {
                        "code": 403,
                        "message": "User Rate Limit Exceeded",
                        "errors": [{ "domain": "usageLimits", "reason": "userRateLimitExceeded", "message": "User Rate Limit Exceeded" }]
                    }
                })))
                .push(json!({ "files": [{ "id": "a", "name": "Budget" }] })),
        );

    let files = sheets::spreadsheet_list().await.unwrap();

    assert_eq!(files.len(), 1);
    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| request.url().contains("/drive/v3/files"))
            .count(),
        2
    );
}

// What each operation sends.

#[laravel::test(app = service_account_app)]
async fn reads_send_the_range_and_the_options(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-reads"))
        .with("sheets.googleapis.com/*", members());

    let sheet = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .range("A1:C3")
        .major_dimension(MajorDimension::Columns)
        .value_render_option(ValueRenderOption::UnformattedValue)
        .date_time_render_option(laravel_google_sheets_api::DateTimeRenderOption::FormattedString);
    sheet.all().await.unwrap();

    let sent = http.sent();
    let read = to_sheets(&sent)[0];
    assert_eq!(
        path(read),
        format!("/v4/spreadsheets/{ID}/values/%27Sheet%201%27%21A1%3AC3")
    );
    assert_eq!(
        query(read),
        [
            ("majorDimension".to_owned(), "COLUMNS".to_owned()),
            (
                "valueRenderOption".to_owned(),
                "UNFORMATTED_VALUE".to_owned()
            ),
            (
                "dateTimeRenderOption".to_owned(),
                "FORMATTED_STRING".to_owned()
            ),
        ]
    );
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
struct Member {
    id: String,
    name: String,
    mail: String,
}

#[laravel::test(app = service_account_app)]
async fn rows_are_keyed_by_the_header_row(_app: Application) {
    let _http = client::fake()
        .with(TOKEN_URL, token("test-access-keyed"))
        .with("sheets.googleapis.com/*", members());
    let sheet = sheets::spreadsheet(ID).sheet("Sheet 1");

    let rows: Vec<Row> = sheet.get().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["name"], "name1");
    assert_eq!(rows[1]["mail"], "");

    let members: Vec<Member> = sheet.get().await.unwrap();
    assert_eq!(
        members[1],
        Member {
            id: "2".to_owned(),
            name: "name2".to_owned(),
            mail: String::new()
        }
    );
    assert_eq!(
        sheet.first().await.unwrap(),
        [json!("id"), json!("name"), json!("mail")]
    );
}

#[laravel::test(app = service_account_app)]
async fn an_update_puts_rows_with_the_value_input_option(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-update"))
        .with(
            "sheets.googleapis.com/*",
            json!({ "spreadsheetId": ID, "updatedRange": "'Sheet 1'!A4:C4", "updatedRows": 1, "updatedColumns": 3, "updatedCells": 3 }),
        );

    let response = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .range("A4")
        .value_input_option(ValueInputOption::UserEntered)
        .update([["3", "name3", "mail3"]])
        .await
        .unwrap();
    assert_eq!(response.updated_cells, 3);
    assert_eq!(response.updated_range, "'Sheet 1'!A4:C4");

    let sent = http.sent();
    let update = to_sheets(&sent)[0];
    assert_eq!(update.method(), Method::PUT);
    assert_eq!(
        path(update),
        format!("/v4/spreadsheets/{ID}/values/%27Sheet%201%27%21A4")
    );
    assert_eq!(
        query_value(update, "valueInputOption").as_deref(),
        Some("USER_ENTERED")
    );
    assert_eq!(
        update.json::<Value>().unwrap(),
        json!({ "range": "'Sheet 1'!A4", "values": [["3", "name3", "mail3"]] })
    );
}

#[laravel::test(app = service_account_app)]
async fn an_append_of_keyed_rows_reads_the_header_and_sends_them_in_its_order(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-append"))
        .with(
            "sheets.googleapis.com/*",
            |request: &SentRequest| {
                if request.method() == Method::GET {
                    client::response().json(values("'Sheet 1'!A1:Z1000", json!([["id", "name", "mail"]])))
                } else {
                    client::response().json(json!({
                        "spreadsheetId": ID,
                        "tableRange": "'Sheet 1'!A1:C3",
                        "updates": { "spreadsheetId": ID, "updatedRange": "'Sheet 1'!A4:C4", "updatedRows": 1, "updatedColumns": 3, "updatedCells": 3 }
                    }))
                }
            },
        );

    let response = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .insert_data_option(InsertDataOption::InsertRows)
        .append([Member {
            id: "4".to_owned(),
            name: "name4".to_owned(),
            mail: "mail4".to_owned(),
        }])
        .await
        .unwrap();
    assert_eq!(response.table_range.as_deref(), Some("'Sheet 1'!A1:C3"));
    assert_eq!(response.updates.updated_rows, 1);

    let sent = http.sent();
    let append = to_sheets(&sent)[1];
    assert_eq!(append.method(), Method::POST);
    assert_eq!(
        path(append),
        format!("/v4/spreadsheets/{ID}/values/%27Sheet%201%27:append")
    );
    assert_eq!(
        query_value(append, "valueInputOption").as_deref(),
        Some("RAW")
    );
    assert_eq!(
        query_value(append, "insertDataOption").as_deref(),
        Some("INSERT_ROWS")
    );
    assert_eq!(
        append.json::<Value>().unwrap()["values"],
        json!([["4", "name4", "mail4"]])
    );

    // A key the header row doesn't have is refused before anything is written.
    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .append([json!({ "id": "5", "email": "typo" })])
        .await
        .unwrap_err();
    assert!(matches!(error, Error::InvalidValues(ref message) if message.contains("`email`")));
}

#[laravel::test(app = service_account_app)]
async fn clear_and_the_batch_operations_send_what_google_documents(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-batch"))
        .with("sheets.googleapis.com/*", |request: &SentRequest| {
            let url = request.url();
            if url.contains(":clear") {
                json!({ "spreadsheetId": ID, "clearedRange": "'Sheet 1'!A1:Z1000" })
            } else if url.contains("values:batchGet") {
                json!({ "spreadsheetId": ID, "valueRanges": [
                    { "range": "Users!A1:B2", "majorDimension": "ROWS", "values": [["a", "b"]] },
                    { "range": "Totals!B2", "majorDimension": "ROWS" }
                ] })
            } else if url.contains("values:batchUpdate") {
                json!({ "spreadsheetId": ID, "totalUpdatedCells": 3, "totalUpdatedSheets": 2, "responses": [{}, {}] })
            } else {
                json!({ "spreadsheetId": ID, "clearedRanges": ["Users!A1:B2"] })
            }
        });
    let spreadsheet = sheets::spreadsheet(ID);

    let cleared = spreadsheet.sheet("Sheet 1").clear().await.unwrap();
    assert_eq!(cleared.cleared_range, "'Sheet 1'!A1:Z1000");

    let ranges = spreadsheet
        .batch_get(["Users!A1:B2", "Totals!B2"])
        .value_render_option(ValueRenderOption::Formula)
        .await
        .unwrap();
    assert_eq!(ranges.len(), 2);
    assert!(ranges[1].values.is_empty());

    let updated = spreadsheet
        .batch_update_values()
        .range("Users!A1", [["a", "b"]])
        .range("Totals!B2", [[42]])
        .value_input_option(ValueInputOption::UserEntered)
        .await
        .unwrap();
    assert_eq!(updated.total_updated_sheets, 2);

    spreadsheet.batch_clear(["Users!A1:B2"]).await.unwrap();

    let sent = http.sent();
    let calls = to_sheets(&sent);
    assert_eq!(
        path(calls[0]),
        format!("/v4/spreadsheets/{ID}/values/%27Sheet%201%27:clear")
    );
    assert_eq!(calls[0].json::<Value>().unwrap(), json!({}));

    assert_eq!(
        path(calls[1]),
        format!("/v4/spreadsheets/{ID}/values:batchGet")
    );
    assert_eq!(
        query(calls[1]),
        [
            ("ranges".to_owned(), "Users!A1:B2".to_owned()),
            ("ranges".to_owned(), "Totals!B2".to_owned()),
            ("valueRenderOption".to_owned(), "FORMULA".to_owned()),
        ]
    );

    assert_eq!(calls[2].method(), Method::POST);
    assert_eq!(
        calls[2].json::<Value>().unwrap(),
        json!({
            "valueInputOption": "USER_ENTERED",
            "data": [
                { "range": "Users!A1", "values": [["a", "b"]] },
                { "range": "Totals!B2", "values": [[42]] }
            ]
        })
    );

    assert_eq!(
        path(calls[3]),
        format!("/v4/spreadsheets/{ID}/values:batchClear")
    );
    assert_eq!(
        calls[3].json::<Value>().unwrap(),
        json!({ "ranges": ["Users!A1:B2"] })
    );
}

#[laravel::test(app = service_account_app)]
async fn sheets_are_listed_added_renamed_and_deleted(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-structure"))
        .with("sheets.googleapis.com/*", |request: &SentRequest| {
            if request.method() == Method::GET {
                client::response().json(json!({ "sheets": [
                    { "properties": { "sheetId": 0, "title": "Sheet 1", "index": 0, "sheetType": "GRID", "gridProperties": { "rowCount": 1000, "columnCount": 26 } } },
                    { "properties": { "sheetId": 123_456, "title": "Old", "index": 1, "sheetType": "GRID", "gridProperties": { "rowCount": 1000, "columnCount": 26 } } }
                ] }))
            } else {
                client::response().json(json!({ "spreadsheetId": ID, "replies": [
                    { "addSheet": { "properties": { "sheetId": 777, "title": "New", "index": 2, "sheetType": "GRID", "gridProperties": { "rowCount": 1000, "columnCount": 26 } } } }
                ] }))
            }
        });
    let spreadsheet = sheets::spreadsheet(ID);

    assert_eq!(
        spreadsheet.sheet_list().await.unwrap(),
        [(0, "Sheet 1".to_owned()), (123_456, "Old".to_owned())]
    );
    assert_eq!(
        spreadsheet.sheet_by_id(123_456).await.unwrap().title(),
        "Old"
    );
    assert!(matches!(
        spreadsheet.sheet_by_id(9).await,
        Err(Error::SheetNotFound { .. })
    ));
    assert_eq!(
        spreadsheet
            .sheet("Old")
            .properties()
            .await
            .unwrap()
            .grid_properties
            .column_count,
        26
    );

    let added = spreadsheet.add_sheet("New").await.unwrap();
    assert_eq!(added.sheet_id, 777);
    spreadsheet.rename_sheet("Old", "Older").await.unwrap();
    spreadsheet.delete_sheet("Old").await.unwrap();
    assert!(matches!(
        spreadsheet.delete_sheet("Missing").await,
        Err(Error::SheetNotFound { .. })
    ));

    let sent = http.sent();
    let calls = to_sheets(&sent);
    assert_eq!(path(calls[0]), format!("/v4/spreadsheets/{ID}"));
    assert_eq!(
        query_value(calls[0], "fields").as_deref(),
        Some("sheets.properties")
    );

    let updates: Vec<Value> = calls
        .iter()
        .filter(|request| request.method() == Method::POST)
        .map(|request| {
            assert_eq!(path(request), format!("/v4/spreadsheets/{ID}:batchUpdate"));
            request.json::<Value>().unwrap()
        })
        .collect();
    assert_eq!(
        updates,
        [
            json!({ "requests": [{ "addSheet": { "properties": { "title": "New" } } }] }),
            json!({ "requests": [{ "updateSheetProperties": { "properties": { "sheetId": 123_456, "title": "Older" }, "fields": "title" } }] }),
            json!({ "requests": [{ "deleteSheet": { "sheetId": 123_456 } }] }),
        ]
    );
}

#[laravel::test(app = service_account_app)]
async fn a_spreadsheet_is_created_and_its_properties_read(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-create"))
        .with("sheets.googleapis.com/*", |request: &SentRequest| {
            if request.method() == Method::POST {
                json!({ "spreadsheetId": "new-spreadsheet-id", "spreadsheetUrl": "https://docs.google.com/spreadsheets/d/new-spreadsheet-id/edit" })
            } else {
                json!({ "properties": { "title": "Report", "locale": "en_GB", "timeZone": "Europe/London", "autoRecalc": "ON_CHANGE", "defaultFormat": {} } })
            }
        });

    let created = sheets::create_spreadsheet("Report")
        .sheet("Users")
        .sheet("Totals")
        .locale("en_GB")
        .time_zone("Europe/London")
        .await
        .unwrap();
    assert_eq!(created.id(), "new-spreadsheet-id");

    let properties = created.properties().await.unwrap();
    assert_eq!(properties.title, "Report");
    assert_eq!(properties.locale, "en_GB");
    assert!(properties.other.contains_key("defaultFormat"));

    let sent = http.sent();
    let calls = to_sheets(&sent);
    assert_eq!(path(calls[0]), "/v4/spreadsheets");
    assert_eq!(
        calls[0].json::<Value>().unwrap(),
        json!({
            "properties": { "title": "Report", "locale": "en_GB", "timeZone": "Europe/London" },
            "sheets": [{ "properties": { "title": "Users" } }, { "properties": { "title": "Totals" } }]
        })
    );
    assert_eq!(
        query_value(calls[1], "fields").as_deref(),
        Some("properties")
    );
}

#[laravel::test(app = service_account_app)]
async fn drive_lists_every_page_and_finds_a_spreadsheet_by_title(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-drive-list"))
        .with("www.googleapis.com/drive/v3/files*", |request: &SentRequest| {
            let q = query_value(request, "q").unwrap_or_default();
            if q.contains("name = ") {
                json!({ "files": [{ "id": "found-id", "name": "Bob's budget", "modifiedTime": "2026-12-01T10:00:00.000Z" }] })
            } else if query_value(request, "pageToken").is_none() {
                json!({ "files": [{ "id": "a", "name": "One" }], "nextPageToken": "page-2" })
            } else {
                json!({ "files": [{ "id": "b", "name": "Two" }] })
            }
        });

    let files = sheets::spreadsheet_list().await.unwrap();
    assert_eq!(
        files
            .iter()
            .map(|file| (file.id.as_str(), file.name.as_str()))
            .collect::<Vec<_>>(),
        [("a", "One"), ("b", "Two")]
    );

    let found = sheets::spreadsheet_by_title("Bob's budget").await.unwrap();
    assert_eq!(found.id(), "found-id");

    let sent = http.sent();
    let lists: Vec<&SentRequest> = sent
        .iter()
        .filter(|request| request.url().contains("/drive/v3/files"))
        .collect();
    assert_eq!(
        query_value(lists[0], "q").as_deref(),
        Some("mimeType = 'application/vnd.google-apps.spreadsheet' and trashed = false")
    );
    assert_eq!(
        query_value(lists[0], "fields").as_deref(),
        Some("nextPageToken, files(id, name, modifiedTime)")
    );
    assert_eq!(query_value(lists[0], "pageSize").as_deref(), Some("1000"));
    assert_eq!(
        query_value(lists[1], "pageToken").as_deref(),
        Some("page-2")
    );
    assert_eq!(
        query_value(lists[2], "q").as_deref(),
        Some(
            "mimeType = 'application/vnd.google-apps.spreadsheet' and name = 'Bob\\'s budget' and trashed = false"
        )
    );
    assert_eq!(
        query_value(lists[2], "orderBy").as_deref(),
        Some("modifiedTime desc")
    );
}

#[laravel::test(app = service_account_app)]
async fn a_title_that_matches_nothing_is_not_found(_app: Application) {
    let _http = client::fake()
        .with(TOKEN_URL, token("test-access-missing"))
        .with("www.googleapis.com/drive/v3/files*", json!({ "files": [] }));

    let error = sheets::spreadsheet_by_title("Nothing").await.unwrap_err();
    assert!(error.is_not_found());
    assert_eq!(
        error.to_string(),
        "No spreadsheet titled `Nothing` was found in Google Drive."
    );
}

#[laravel::test(app = service_account_app)]
async fn any_other_endpoint_is_one_request_away(_app: Application) {
    let http = client::fake()
        .with(TOKEN_URL, token("test-access-raw"))
        .with(
            "sheets.googleapis.com/*",
            json!({ "metadataId": 7, "metadataKey": "owner" }),
        )
        .with(
            "www.googleapis.com/drive/v3/*",
            json!({ "id": ID, "name": "Members" }),
        );

    let metadata: Value = sheets::request(
        Method::GET,
        format!("v4/spreadsheets/{ID}/developerMetadata/7"),
    )
    .query([("fields", "metadataKey")])
    .json_response()
    .await
    .unwrap();
    assert_eq!(metadata["metadataKey"], "owner");

    let file = sheets::drive_request(Method::GET, format!("files/{ID}"))
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.json::<Value>().unwrap()["name"], "Members");

    let sent = http.sent();
    assert_eq!(
        path(&sent[1]),
        format!("/v4/spreadsheets/{ID}/developerMetadata/7")
    );
    assert_eq!(
        query_value(&sent[1], "fields").as_deref(),
        Some("metadataKey")
    );
    assert!(
        sent[2]
            .url()
            .starts_with(&format!("https://www.googleapis.com/drive/v3/files/{ID}"))
    );
    assert!(sent[2].has_header("authorization", "Bearer test-access-raw"));
}

fn without_provider_app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create()
}

#[laravel::test(app = without_provider_app)]
async fn without_the_provider_calls_say_to_register_it(_app: Application) {
    let error = sheets::spreadsheet(ID)
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();
    assert_eq!(error, Error::ProviderNotRegistered);
    assert!(sheets::client().is_err());
}
