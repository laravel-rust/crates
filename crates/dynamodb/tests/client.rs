//! What reaches AWS: signed requests, retries, errors, and every place credentials come from.
//!
//! The framework's HTTP fake stands in for AWS: DynamoDB's regional endpoint, the instance
//! metadata service, the container credentials endpoint and STS.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::http::client::{self, Request};
use laravel::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel_dynamodb::{
    CredentialSource, Credentials, DynamoDbConfig, DynamoDbServiceProvider, Error,
};
use serde_json::{Value, json};

const DYNAMODB: &str = "dynamodb.eu-west-1.amazonaws.com/*";

static FILES: AtomicUsize = AtomicUsize::new(0);

/// A file of its own for one test.
fn file(contents: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "laravel-dynamodb-test-{}-{}",
        std::process::id(),
        FILES.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::write(&path, contents).unwrap();
    path.to_string_lossy().into_owned()
}

/// An application whose `aws` connection is in `eu-west-1`, with no credentials on the machine
/// unless the test gives some.
fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(DynamoDbServiceProvider);
        })
        .with_env("DYNAMODB_REGION", "eu-west-1")
        .with_env("AWS_SHARED_CREDENTIALS_FILE", "/nonexistent/credentials")
}

fn with_keys() -> Application {
    configure()
        .with_env("DYNAMODB_KEY", "AKIDSTATIC")
        .with_env("DYNAMODB_SECRET", "static-secret")
        .with_env("AWS_SESSION_TOKEN", "static-token")
        .create()
}

fn with_one_try() -> Application {
    configure()
        .with_env("DYNAMODB_KEY", "AKIDSTATIC")
        .with_env("DYNAMODB_SECRET", "static-secret")
        .with_env("DYNAMODB_TRIES", "1")
        .create()
}

fn with_instance_role() -> Application {
    configure()
        .with_env("DYNAMODB_CONNECTION", "aws_iam_role")
        .create()
}

fn with_nothing() -> Application {
    configure()
        .with_env("DYNAMODB_CONNECTION", "aws_iam_role")
        .with_env("AWS_EC2_METADATA_DISABLED", "true")
        .create()
}

async fn list_tables() -> Result<Value, Error> {
    laravel_dynamodb::connection(None)?
        .call("ListTables", json!({}))
        .await
}

fn credential(request: &Request) -> Option<&str> {
    request
        .header("authorization")?
        .strip_prefix("AWS4-HMAC-SHA256 Credential=")?
        .split('/')
        .next()
}

fn to_dynamodb(request: &Request) -> bool {
    request
        .url()
        .starts_with("https://dynamodb.eu-west-1.amazonaws.com")
}

#[laravel::test(app = with_keys)]
async fn requests_go_to_the_regional_endpoint_signed_with_the_configured_keys(app: Application) {
    let http = client::fake().with(DYNAMODB, json!({ "TableNames": ["orders"] }));

    let answer = list_tables().await.unwrap();
    assert_eq!(answer["TableNames"], json!(["orders"]));

    http.assert_sent(|request| {
        let authorization = request.header("authorization").unwrap_or_default();
        let date = request.header("x-amz-date").unwrap_or_default();
        let signature = authorization
            .rsplit("Signature=")
            .next()
            .unwrap_or_default();

        request.method() == laravel::http::Method::POST
            && request.url() == "https://dynamodb.eu-west-1.amazonaws.com/"
            && request.has_header("x-amz-target", "DynamoDB_20120810.ListTables")
            && request.has_header("content-type", "application/x-amz-json-1.0")
            && request.has_header("x-amz-security-token", "static-token")
            && date.len() == 16
            && date.ends_with('Z')
            && authorization.starts_with(&format!(
                "AWS4-HMAC-SHA256 Credential=AKIDSTATIC/{}/eu-west-1/dynamodb/aws4_request, ",
                &date[..8]
            ))
            && authorization.contains(
                "SignedHeaders=content-type;host;x-amz-date;x-amz-security-token;x-amz-target, ",
            )
            && signature.len() == 64
            && signature.chars().all(|c| c.is_ascii_hexdigit())
            && request.body() == b"{}"
    });

    let _ = app;
}

#[laravel::test(app = with_keys)]
async fn throttled_and_failed_requests_are_tried_again(app: Application) {
    let http = client::fake().with(
        DYNAMODB,
        client::sequence()
            .push(client::response().status(400).json(json!({
                "__type": "com.amazonaws.dynamodb.v20120810#ProvisionedThroughputExceededException",
                "message": "The level of configured provisioned throughput for the table was exceeded.",
            })))
            .push(client::response().status(500).json(json!({
                "__type": "com.amazonaws.dynamodb.v20120810#InternalServerError",
                "message": "Internal server error",
            })))
            .push(json!({ "TableNames": [] })),
    );

    list_tables().await.unwrap();
    http.assert_sent_count(3);

    let _ = app;
}

#[laravel::test(app = with_one_try)]
async fn dynamodbs_errors_keep_their_names(app: Application) {
    let _http = client::fake().with(
        DYNAMODB,
        client::sequence()
            .push(client::response().status(400).json(json!({
                "__type": "com.amazonaws.dynamodb.v20120810#ProvisionedThroughputExceededException",
                "message": "slow down",
            })))
            .push(client::response().status(400).json(json!({
                "__type": "com.amazonaws.dynamodb.v20120810#ConditionalCheckFailedException",
                "message": "The conditional request failed",
            })))
            .push(client::response().status(400).json(json!({
                "__type": "com.amazon.coral.validate#ValidationException",
                "Message": "One or more parameter values were invalid",
            })))
            .push(
                client::response()
                    .status(502)
                    .body("<html>Bad gateway</html>"),
            )
            .push(client::failed_connection()),
    );

    let throttled = list_tables().await.unwrap_err();
    assert!(throttled.is_throttled(), "{throttled:?}");

    let connection = laravel_dynamodb::connection(None).unwrap();
    let failed = connection
        .call("PutItem", json!({ "TableName": "orders", "Item": {} }))
        .await
        .unwrap_err();
    assert_eq!(
        failed,
        Error::ConditionFailed {
            operation: "PutItem".to_owned(),
            table: "orders".to_owned()
        }
    );
    assert_eq!(
        failed.to_string(),
        "The condition of the PutItem on `orders` wasn't met, so nothing was written."
    );

    let invalid = list_tables().await.unwrap_err();
    assert_eq!(
        invalid,
        Error::Service {
            operation: "ListTables".to_owned(),
            status: 400,
            code: "ValidationException".to_owned(),
            message: "One or more parameter values were invalid".to_owned(),
        }
    );

    let gateway = list_tables().await.unwrap_err();
    assert_eq!(gateway.code(), Some("HTTP 502"));

    let unreachable = list_tables().await.unwrap_err();
    assert!(
        matches!(unreachable, Error::Unreachable { .. }),
        "{unreachable:?}"
    );

    let _ = app;
}

fn imds(expires_in_minutes: i64) -> client::HttpFake {
    let expires: Timestamp = laravel::now().timestamp() + expires_in_minutes.minutes();
    client::fake()
        .with("169.254.169.254/latest/api/token", "IMDS-SESSION")
        .with(
            "169.254.169.254/latest/meta-data/iam/security-credentials/app-role",
            json!({
                "Code": "Success",
                "AccessKeyId": "ASIAINSTANCE",
                "SecretAccessKey": "instance-secret",
                "Token": "instance-token",
                "Expiration": expires.to_string(),
            }),
        )
        .with(
            "169.254.169.254/latest/meta-data/iam/security-credentials/",
            "app-role\n",
        )
        .with(DYNAMODB, json!({ "TableNames": [] }))
}

#[laravel::test(app = with_instance_role)]
async fn an_instance_role_signs_through_the_metadata_service_and_is_kept(app: Application) {
    let http = imds(6 * 60);

    list_tables().await.unwrap();
    list_tables().await.unwrap();

    http.assert_sent(|request| {
        request.method() == laravel::http::Method::PUT
            && request.url().ends_with("/latest/api/token")
            && request.has_header("x-aws-ec2-metadata-token-ttl-seconds", "21600")
    });
    http.assert_sent(|request| {
        request.url().ends_with("/security-credentials/app-role")
            && request.has_header("x-aws-ec2-metadata-token", "IMDS-SESSION")
    });
    let signed: Vec<Request> = http.sent().into_iter().filter(to_dynamodb).collect();
    assert_eq!(signed.len(), 2);
    assert!(
        signed
            .iter()
            .all(|request| credential(request) == Some("ASIAINSTANCE")
                && request.has_header("x-amz-security-token", "instance-token"))
    );
    // Fetched once, for both requests.
    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| request.url().ends_with("/api/token"))
            .count(),
        1
    );

    let _ = app;
}

#[laravel::test(app = with_instance_role)]
async fn credentials_about_to_expire_are_fetched_again(app: Application) {
    let http = imds(2);

    list_tables().await.unwrap();
    list_tables().await.unwrap();

    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| request.url().ends_with("/api/token"))
            .count(),
        2
    );

    let _ = app;
}

fn with_container() -> Application {
    configure()
        .with_env("DYNAMODB_CONNECTION", "aws_iam_role")
        .with_env(
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
            "http://169.254.170.23/v1/credentials",
        )
        .with_env("AWS_CONTAINER_AUTHORIZATION_TOKEN", "pod-identity-token")
        .create()
}

#[laravel::test(app = with_container)]
async fn a_container_signs_with_its_task_or_pod_credentials(app: Application) {
    let http = client::fake()
        .with(
            "169.254.170.23/v1/credentials",
            json!({
                "AccessKeyId": "ASIACONTAINER",
                "SecretAccessKey": "container-secret",
                "Token": "container-token",
                "Expiration": "2099-01-01T00:00:00Z",
            }),
        )
        .with(DYNAMODB, json!({ "TableNames": [] }));

    list_tables().await.unwrap();

    http.assert_sent(|request| {
        request.url() == "http://169.254.170.23/v1/credentials"
            && request.has_header("authorization", "pod-identity-token")
    });
    http.assert_sent(|request| {
        to_dynamodb(request) && credential(request) == Some("ASIACONTAINER")
    });

    let _ = app;
}

fn with_web_identity() -> Application {
    configure()
        .with_env("DYNAMODB_CONNECTION", "aws_iam_role")
        .with_env(
            "AWS_WEB_IDENTITY_TOKEN_FILE",
            file("eyJhbGciOiJSUzI1NiJ9.service-account\n"),
        )
        .with_env("AWS_ROLE_ARN", "arn:aws:iam::123456789012:role/orders")
        .with_env("AWS_ROLE_SESSION_NAME", "orders-api")
        .create()
}

#[laravel::test(app = with_web_identity)]
async fn a_service_account_assumes_its_role_with_sts(app: Application) {
    let http = client::fake()
        .with(
            "sts.eu-west-1.amazonaws.com/*",
            "<AssumeRoleWithWebIdentityResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\">\
             <AssumeRoleWithWebIdentityResult><Credentials>\
             <SessionToken>web-token</SessionToken><SecretAccessKey>web-secret</SecretAccessKey>\
             <Expiration>2099-01-01T00:00:00Z</Expiration><AccessKeyId>ASIAWEB</AccessKeyId>\
             </Credentials></AssumeRoleWithWebIdentityResult></AssumeRoleWithWebIdentityResponse>",
        )
        .with(DYNAMODB, json!({ "TableNames": [] }));

    list_tables().await.unwrap();

    http.assert_sent(|request| {
        let form = request.data();
        request.url() == "https://sts.eu-west-1.amazonaws.com/"
            && form["Action"] == "AssumeRoleWithWebIdentity"
            && form["RoleArn"] == "arn:aws:iam::123456789012:role/orders"
            && form["RoleSessionName"] == "orders-api"
            && form["WebIdentityToken"] == "eyJhbGciOiJSUzI1NiJ9.service-account"
            && request.header("authorization").is_none()
    });
    http.assert_sent(|request| {
        to_dynamodb(request)
            && credential(request) == Some("ASIAWEB")
            && request.has_header("x-amz-security-token", "web-token")
    });

    let _ = app;
}

fn with_profile() -> Application {
    configure()
        .with_env("DYNAMODB_CONNECTION", "aws_iam_role")
        .with_env(
            "AWS_SHARED_CREDENTIALS_FILE",
            file("[default]\naws_access_key_id = AKIDDEFAULT\naws_secret_access_key = a\n\n[staging]\naws_access_key_id = AKIDSTAGING\naws_secret_access_key = b\n"),
        )
        .with_env("AWS_PROFILE", "staging")
        .create()
}

#[laravel::test(app = with_profile)]
async fn a_profile_of_the_shared_credentials_file_signs(app: Application) {
    let http = client::fake().with(DYNAMODB, json!({ "TableNames": [] }));

    list_tables().await.unwrap();

    http.assert_sent(|request| credential(request) == Some("AKIDSTAGING"));
    http.assert_sent_count(1);

    let _ = app;
}

#[laravel::test(app = with_nothing)]
async fn without_credentials_nothing_is_sent_and_the_error_says_where_it_looked(app: Application) {
    let http = client::fake();

    let error = list_tables().await.unwrap_err();
    let Error::Credentials { connection, reason } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(connection, "aws_iam_role");
    assert!(
        reason.contains("no profile `default` in /nonexistent/credentials"),
        "{reason}"
    );
    assert!(
        reason.contains("instance metadata service is switched off"),
        "{reason}"
    );
    http.assert_nothing_sent();

    let _ = app;
}

fn with_custom_provider() -> Application {
    configure()
        .with_config(|config, _| {
            let dynamodb = config.section_mut::<DynamoDbConfig>();
            if let Some(aws) = dynamodb.connections.get_mut("aws") {
                aws.credentials = CredentialSource::custom(|| async {
                    Ok(Credentials::new("AKIDCUSTOM", "custom-secret"))
                });
            }
        })
        .create()
}

#[laravel::test(app = with_custom_provider)]
async fn your_own_provider_can_give_the_credentials(app: Application) {
    let http = client::fake().with(DYNAMODB, json!({ "TableNames": [] }));

    list_tables().await.unwrap();

    http.assert_sent(|request| credential(request) == Some("AKIDCUSTOM"));

    let _ = app;
}
