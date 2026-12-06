//! The credentials requests are signed with, and where they come from.

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use laravel::config::Env;
use laravel::http::client::{Client, Error as ClientError};
use laravel::time::{Timestamp, ToSpan};
use serde::Deserialize;
use tokio::sync::Mutex;

/// Credentials that expire within this time are fetched again before a request.
const REFRESH_BEFORE: Duration = Duration::from_secs(5 * 60);

/// Where ECS puts the credentials endpoint for `AWS_CONTAINER_CREDENTIALS_RELATIVE_URI`.
const ECS_ENDPOINT: &str = "http://169.254.170.2";

/// The EC2 instance metadata service.
const IMDS_ENDPOINT: &str = "http://169.254.169.254";

/// An AWS access key, with a session token when it is temporary.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    access_key_id: String,
    secret_access_key: String,
    session_token: Option<String>,
    expires_at: Option<Timestamp>,
}

impl Credentials {
    /// An access key and its secret.
    pub fn new(access_key_id: impl Into<String>, secret_access_key: impl Into<String>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            session_token: None,
            expires_at: None,
        }
    }

    /// Add the session token of temporary credentials.
    #[must_use]
    pub fn with_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(token.into());
        self
    }

    /// Say when temporary credentials expire, so they are fetched again before then.
    #[must_use]
    pub fn expiring_at(mut self, at: Timestamp) -> Self {
        self.expires_at = Some(at);
        self
    }

    /// The access key ID, such as `AKIAIOSFODNN7EXAMPLE`.
    #[must_use]
    pub fn access_key_id(&self) -> &str {
        &self.access_key_id
    }

    pub(crate) fn secret_access_key(&self) -> &str {
        &self.secret_access_key
    }

    /// The session token, for temporary credentials.
    #[must_use]
    pub fn session_token(&self) -> Option<&str> {
        self.session_token.as_deref()
    }

    /// When temporary credentials expire.
    #[must_use]
    pub fn expires_at(&self) -> Option<Timestamp> {
        self.expires_at
    }

    /// Whether they can still be used for a while.
    fn fresh(&self) -> bool {
        self.expires_at.is_none_or(|at| {
            let now = Timestamp::try_from(SystemTime::now()).unwrap_or(Timestamp::UNIX_EPOCH);
            let margin = i64::try_from(REFRESH_BEFORE.as_secs()).unwrap_or(300);

            now.checked_add(margin.seconds())
                .is_ok_and(|soon| soon < at)
        })
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[FILTERED]")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "[FILTERED]"),
            )
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// The future a [`ProvideCredentials`] returns.
pub type CredentialsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Credentials, String>> + Send + 'a>>;

/// Your own source of credentials, for [`CredentialSource::Custom`].
///
/// A closure that returns a future of `Result<Credentials, String>` is one:
///
/// ```
/// use laravel_dynamodb::{CredentialSource, Credentials};
///
/// let source = CredentialSource::custom(|| async {
///     Ok(Credentials::new("AKIAIOSFODNN7EXAMPLE", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"))
/// });
/// # let _ = source;
/// ```
///
/// The error is a sentence saying why there are no credentials. Credentials that say when
/// they expire are kept until shortly before then; others are asked for once.
pub trait ProvideCredentials: Send + Sync + 'static {
    /// Fetch credentials.
    fn provide(&self) -> CredentialsFuture<'_>;
}

impl<F, Fut> ProvideCredentials for F
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Credentials, String>> + Send + 'static,
{
    fn provide(&self) -> CredentialsFuture<'_> {
        Box::pin(self())
    }
}

/// Where a connection gets the credentials it signs requests with.
#[derive(Clone)]
#[non_exhaustive]
pub enum CredentialSource {
    /// An access key from the configuration.
    Static(Credentials),
    /// AWS's chain of places, tried in order: a profile in the shared credentials file, a web
    /// identity token (EKS), the container's credentials endpoint (ECS, EKS Pod Identity),
    /// and the EC2 instance metadata service.
    Default(DefaultChain),
    /// Your own provider.
    Custom(Arc<dyn ProvideCredentials>),
}

impl CredentialSource {
    /// Credentials from your own provider, such as a closure.
    pub fn custom(provider: impl ProvideCredentials) -> Self {
        Self::Custom(Arc::new(provider))
    }

    /// The access key ID of static credentials.
    #[must_use]
    pub fn access_key_id(&self) -> Option<&str> {
        match self {
            Self::Static(credentials) => Some(credentials.access_key_id()),
            _ => None,
        }
    }
}

impl fmt::Debug for CredentialSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(credentials) => {
                formatter.debug_tuple("Static").field(credentials).finish()
            }
            Self::Default(chain) => formatter.debug_tuple("Default").field(chain).finish(),
            Self::Custom(_) => formatter.write_str("Custom(..)"),
        }
    }
}

impl From<Credentials> for CredentialSource {
    fn from(credentials: Credentials) -> Self {
        Self::Static(credentials)
    }
}

/// The places AWS's default chain looks for credentials, read from the environment variables
/// AWS's own SDKs read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DefaultChain {
    /// The profile to read from the shared credentials file: `AWS_PROFILE`, or `default`.
    pub profile: String,
    /// The shared credentials file: `AWS_SHARED_CREDENTIALS_FILE`, or `~/.aws/credentials`.
    pub credentials_file: Option<PathBuf>,
    /// The file holding a web identity token: `AWS_WEB_IDENTITY_TOKEN_FILE`.
    pub web_identity_token_file: Option<PathBuf>,
    /// The role to assume with the web identity token: `AWS_ROLE_ARN`.
    pub role_arn: Option<String>,
    /// The session name for the assumed role: `AWS_ROLE_SESSION_NAME`.
    pub role_session_name: Option<String>,
    /// Where STS is asked to assume the role: `AWS_ENDPOINT_URL_STS`, or the region's STS.
    pub sts_endpoint: Option<String>,
    /// The container's credentials endpoint: `AWS_CONTAINER_CREDENTIALS_FULL_URI`, or
    /// `AWS_CONTAINER_CREDENTIALS_RELATIVE_URI` on ECS's address.
    pub container_endpoint: Option<String>,
    /// The token for the container's endpoint: `AWS_CONTAINER_AUTHORIZATION_TOKEN`.
    pub container_token: Option<String>,
    /// A file holding that token: `AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE`.
    pub container_token_file: Option<PathBuf>,
    /// Whether the EC2 instance metadata service is asked: off with
    /// `AWS_EC2_METADATA_DISABLED=true`.
    pub instance_metadata: bool,
    /// The instance metadata service: `AWS_EC2_METADATA_SERVICE_ENDPOINT`, or
    /// `http://169.254.169.254`.
    pub instance_metadata_endpoint: String,
}

impl Default for DefaultChain {
    fn default() -> Self {
        Self {
            profile: "default".to_owned(),
            credentials_file: None,
            web_identity_token_file: None,
            role_arn: None,
            role_session_name: None,
            sts_endpoint: None,
            container_endpoint: None,
            container_token: None,
            container_token_file: None,
            instance_metadata: true,
            instance_metadata_endpoint: IMDS_ENDPOINT.to_owned(),
        }
    }
}

impl DefaultChain {
    /// Read the chain's places from the environment.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let home = env
            .get::<String>("HOME")
            .or_else(|| env.get::<String>("USERPROFILE"));
        let container_endpoint = env
            .get::<String>("AWS_CONTAINER_CREDENTIALS_FULL_URI")
            .or_else(|| {
                env.get::<String>("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI")
                    .map(|path| format!("{ECS_ENDPOINT}{path}"))
            });

        Self {
            profile: env
                .get("AWS_PROFILE")
                .unwrap_or_else(|| "default".to_owned()),
            credentials_file: env
                .get::<String>("AWS_SHARED_CREDENTIALS_FILE")
                .map(PathBuf::from)
                .or_else(|| home.map(|home| Path::new(&home).join(".aws").join("credentials"))),
            web_identity_token_file: env
                .get::<String>("AWS_WEB_IDENTITY_TOKEN_FILE")
                .map(PathBuf::from),
            role_arn: env.get("AWS_ROLE_ARN"),
            role_session_name: env.get("AWS_ROLE_SESSION_NAME"),
            sts_endpoint: env.get("AWS_ENDPOINT_URL_STS"),
            container_endpoint,
            container_token: env.get("AWS_CONTAINER_AUTHORIZATION_TOKEN"),
            container_token_file: env
                .get::<String>("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE")
                .map(PathBuf::from),
            instance_metadata: !env
                .get::<bool>("AWS_EC2_METADATA_DISABLED")
                .unwrap_or(false),
            instance_metadata_endpoint: env
                .get::<String>("AWS_EC2_METADATA_SERVICE_ENDPOINT")
                .map(|endpoint| endpoint.trim_end_matches('/').to_owned())
                .unwrap_or_else(|| IMDS_ENDPOINT.to_owned()),
        }
    }

    /// Try each place in turn.
    async fn resolve(&self, region: &str, http: &Client) -> Result<Credentials, String> {
        let mut missing = Vec::new();

        match self.profile_credentials() {
            Ok(Some(credentials)) => return Ok(credentials),
            Ok(None) => missing.push(match &self.credentials_file {
                Some(file) => format!("no profile `{}` in {}", self.profile, file.display()),
                None => "no shared credentials file".to_owned(),
            }),
            Err(reason) => return Err(reason),
        }

        if let (Some(file), Some(role)) = (&self.web_identity_token_file, &self.role_arn) {
            return self.web_identity(file, role, region, http).await;
        }

        if let Some(endpoint) = &self.container_endpoint {
            return self.container(endpoint, http).await;
        }

        if self.instance_metadata {
            match self.instance(http).await {
                Ok(credentials) => return Ok(credentials),
                Err(reason) => missing.push(reason),
            }
        } else {
            missing.push("the instance metadata service is switched off".to_owned());
        }

        Err(missing.join("; "))
    }

    /// The profile's keys in the shared credentials file.
    fn profile_credentials(&self) -> Result<Option<Credentials>, String> {
        let Some(file) = &self.credentials_file else {
            return Ok(None);
        };
        let Ok(text) = std::fs::read_to_string(file) else {
            return Ok(None);
        };
        let Some(values) = ini_section(&text, &self.profile) else {
            return Ok(None);
        };
        let value = |name: &str| {
            values
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        };

        match (value("aws_access_key_id"), value("aws_secret_access_key")) {
            (Some(key), Some(secret)) => {
                let mut credentials = Credentials::new(key, secret);
                if let Some(token) = value("aws_session_token") {
                    credentials = credentials.with_session_token(token);
                }
                Ok(Some(credentials))
            }
            _ => Err(format!(
                "the profile `{}` in {} has no aws_access_key_id and aws_secret_access_key; \
                 profiles that use SSO, a process or a role aren't read",
                self.profile,
                file.display()
            )),
        }
    }

    /// Assume the role with the web identity token, as EKS's service accounts do.
    async fn web_identity(
        &self,
        file: &Path,
        role: &str,
        region: &str,
        http: &Client,
    ) -> Result<Credentials, String> {
        let token = std::fs::read_to_string(file).map_err(|error| {
            format!(
                "the web identity token file {} couldn't be read: {error}",
                file.display()
            )
        })?;
        let endpoint = self
            .sts_endpoint
            .clone()
            .unwrap_or_else(|| format!("https://sts.{region}.amazonaws.com"));
        let session = self
            .role_session_name
            .clone()
            .unwrap_or_else(|| format!("laravel-dynamodb-{}", std::process::id()));

        let response = http
            .post(format!("{}/", endpoint.trim_end_matches('/')))
            .form([
                ("Action", "AssumeRoleWithWebIdentity"),
                ("Version", "2011-06-15"),
                ("RoleArn", role),
                ("RoleSessionName", session.as_str()),
                ("WebIdentityToken", token.trim()),
            ])
            .timeout(5.seconds())
            .await
            .map_err(|error| format!("STS at {endpoint} couldn't be reached: {error}"))?;
        let body = response.text();

        if !response.successful() {
            return Err(format!(
                "STS refused to assume the role {role}: {}",
                xml_value(&body, "Message").unwrap_or_else(|| short(&body))
            ));
        }

        let credentials = Credentials::new(
            xml_value(&body, "AccessKeyId").ok_or("STS's answer has no AccessKeyId")?,
            xml_value(&body, "SecretAccessKey").ok_or("STS's answer has no SecretAccessKey")?,
        );
        let credentials = match xml_value(&body, "SessionToken") {
            Some(token) => credentials.with_session_token(token),
            None => credentials,
        };

        Ok(expiring(
            credentials,
            xml_value(&body, "Expiration").as_deref(),
        ))
    }

    /// Ask the container's credentials endpoint, as ECS tasks and EKS Pod Identity do.
    async fn container(&self, endpoint: &str, http: &Client) -> Result<Credentials, String> {
        allowed_container_endpoint(endpoint)?;

        let token = match (&self.container_token_file, &self.container_token) {
            (Some(file), _) => Some(
                std::fs::read_to_string(file)
                    .map_err(|error| {
                        format!(
                            "the container token file {} couldn't be read: {error}",
                            file.display()
                        )
                    })?
                    .trim()
                    .to_owned(),
            ),
            (None, token) => token.clone(),
        };

        let mut request = http.get(endpoint).timeout(2.seconds());
        if let Some(token) = token {
            request = request.header("authorization", token);
        }
        let response = request.await.map_err(|error| {
            format!("the container credentials endpoint couldn't be reached: {error}")
        })?;
        if !response.successful() {
            return Err(format!(
                "the container credentials endpoint answered {}",
                response.status()
            ));
        }

        endpoint_credentials(&response.text())
            .map_err(|reason| format!("the container credentials endpoint's answer: {reason}"))
    }

    /// Ask the EC2 instance metadata service, with a session token (IMDSv2).
    async fn instance(&self, http: &Client) -> Result<Credentials, String> {
        let base = &self.instance_metadata_endpoint;
        let unreachable = |error: ClientError| {
            format!("the instance metadata service at {base} couldn't be reached: {error}")
        };

        let token = http
            .put(format!("{base}/latest/api/token"))
            .header("x-aws-ec2-metadata-token-ttl-seconds", "21600")
            .timeout(1.seconds())
            .await
            .map_err(unreachable)?;
        if !token.successful() {
            return Err(format!(
                "the instance metadata service at {base} refused a session token ({})",
                token.status()
            ));
        }
        let token = token.text().trim().to_owned();

        let roles = http
            .get(format!("{base}/latest/meta-data/iam/security-credentials/"))
            .header("x-aws-ec2-metadata-token", &token)
            .timeout(1.seconds())
            .await
            .map_err(unreachable)?;
        let role = roles
            .text()
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if !roles.successful() || role.is_empty() {
            return Err(format!("the instance at {base} has no IAM role attached"));
        }

        let credentials = http
            .get(format!(
                "{base}/latest/meta-data/iam/security-credentials/{role}"
            ))
            .header("x-aws-ec2-metadata-token", &token)
            .timeout(1.seconds())
            .await
            .map_err(unreachable)?;
        if !credentials.successful() {
            return Err(format!(
                "the instance metadata service answered {} for the role {role}",
                credentials.status()
            ));
        }

        endpoint_credentials(&credentials.text())
            .map_err(|reason| format!("the instance metadata service's answer: {reason}"))
    }
}

/// The JSON the container endpoint and the instance metadata service answer with.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EndpointCredentials {
    access_key_id: String,
    secret_access_key: String,
    token: Option<String>,
    expiration: Option<String>,
    code: Option<String>,
    message: Option<String>,
}

fn endpoint_credentials(body: &str) -> Result<Credentials, String> {
    let answer: EndpointCredentials =
        serde_json::from_str(body).map_err(|error| error.to_string())?;
    if let Some(code) = answer.code.as_deref().filter(|code| *code != "Success") {
        return Err(format!("{code}: {}", answer.message.unwrap_or_default()));
    }

    let mut credentials = Credentials::new(answer.access_key_id, answer.secret_access_key);
    if let Some(token) = answer.token {
        credentials = credentials.with_session_token(token);
    }

    Ok(expiring(credentials, answer.expiration.as_deref()))
}

fn expiring(credentials: Credentials, expiration: Option<&str>) -> Credentials {
    match expiration.and_then(|at| at.parse::<Timestamp>().ok()) {
        Some(at) => credentials.expiring_at(at),
        None => credentials,
    }
}

/// AWS's SDKs send the container's token only to the link-local addresses of ECS and EKS, to
/// the machine itself, or over HTTPS.
fn allowed_container_endpoint(endpoint: &str) -> Result<(), String> {
    let url = laravel::http::client::reqwest::Url::parse(endpoint).map_err(|error| {
        format!("the container credentials endpoint `{endpoint}` isn't a URL: {error}")
    })?;
    let host = url.host_str().unwrap_or_default();
    let local = matches!(
        host,
        "localhost" | "127.0.0.1" | "[::1]" | "169.254.170.2" | "169.254.170.23" | "[fd00:ec2::23]"
    ) || host.starts_with("127.");

    if url.scheme() == "https" || (url.scheme() == "http" && local) {
        Ok(())
    } else {
        Err(format!(
            "the container credentials endpoint `{endpoint}` must use HTTPS, or be on this machine or ECS's or EKS's link-local address"
        ))
    }
}

/// The `key = value` lines of an INI section.
fn ini_section(text: &str, name: &str) -> Option<Vec<(String, String)>> {
    let mut found = None;
    let mut values = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            if found.is_some() {
                break;
            }
            if section.trim() == name {
                found = Some(());
            }
            continue;
        }
        if found.is_some()
            && let Some((key, value)) = line.split_once('=')
        {
            values.push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }

    found.map(|()| values)
}

/// The text of the first element with this name.
fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = start + xml[start..].find(&format!("</{tag}>"))?;

    Some(
        xml[start..end]
            .trim()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

fn short(text: &str) -> String {
    text.chars().take(200).collect()
}

/// A connection's credentials, fetched when needed and kept until shortly before they expire.
pub(crate) struct CredentialCache {
    source: CredentialSource,
    current: Mutex<Option<Credentials>>,
}

impl CredentialCache {
    pub(crate) fn new(source: CredentialSource) -> Self {
        Self {
            source,
            current: Mutex::new(None),
        }
    }

    pub(crate) async fn get(&self, region: &str, http: &Client) -> Result<Credentials, String> {
        if let CredentialSource::Static(credentials) = &self.source {
            return Ok(credentials.clone());
        }

        let mut current = self.current.lock().await;
        if let Some(credentials) = current.as_ref().filter(|credentials| credentials.fresh()) {
            return Ok(credentials.clone());
        }

        let credentials = match &self.source {
            CredentialSource::Static(credentials) => credentials.clone(),
            CredentialSource::Default(chain) => chain.resolve(region, http).await?,
            CredentialSource::Custom(provider) => provider.provide().await?,
        };
        *current = Some(credentials.clone());

        Ok(credentials)
    }
}

impl fmt::Debug for CredentialCache {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialCache")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// The client credentials are fetched with: the application's, so tests can fake it.
pub(crate) fn http() -> Client {
    Client::new().user_agent(concat!("laravel-dynamodb/", env!("CARGO_PKG_VERSION")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        let mut env = Env::default();
        env.set(
            vars.iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        );
        env
    }

    #[test]
    fn the_chain_reads_the_variables_aws_sdks_read() {
        let chain = DefaultChain::from_env(&env(&[
            ("HOME", "/home/app"),
            ("AWS_PROFILE", "staging"),
            ("AWS_WEB_IDENTITY_TOKEN_FILE", "/var/run/token"),
            ("AWS_ROLE_ARN", "arn:aws:iam::123456789012:role/app"),
            (
                "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
                "/v2/credentials/abc",
            ),
            ("AWS_EC2_METADATA_DISABLED", "true"),
        ]));

        assert_eq!(chain.profile, "staging");
        assert_eq!(
            chain.credentials_file,
            Some(PathBuf::from("/home/app/.aws/credentials"))
        );
        assert_eq!(
            chain.web_identity_token_file,
            Some(PathBuf::from("/var/run/token"))
        );
        assert_eq!(
            chain.role_arn.as_deref(),
            Some("arn:aws:iam::123456789012:role/app")
        );
        assert_eq!(
            chain.container_endpoint.as_deref(),
            Some("http://169.254.170.2/v2/credentials/abc")
        );
        assert!(!chain.instance_metadata);
    }

    #[test]
    fn a_full_container_uri_wins_over_a_relative_one() {
        let chain = DefaultChain::from_env(&env(&[
            (
                "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
                "/v2/credentials/abc",
            ),
            (
                "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                "http://169.254.170.23/v1/credentials",
            ),
        ]));

        assert_eq!(
            chain.container_endpoint.as_deref(),
            Some("http://169.254.170.23/v1/credentials")
        );
    }

    #[test]
    fn a_profile_is_read_from_the_shared_credentials_file() {
        let text = "\
            # comment\n\
            [default]\n\
            aws_access_key_id = AKIDDEFAULT\n\
            aws_secret_access_key = default-secret\n\
            \n\
            [staging]\n\
            aws_access_key_id=AKIDSTAGING\n\
            aws_secret_access_key=staging-secret\n\
            aws_session_token = token\n";

        let staging = ini_section(text, "staging").unwrap();
        assert_eq!(
            staging,
            [
                ("aws_access_key_id".to_owned(), "AKIDSTAGING".to_owned()),
                (
                    "aws_secret_access_key".to_owned(),
                    "staging-secret".to_owned()
                ),
                ("aws_session_token".to_owned(), "token".to_owned()),
            ]
        );
        assert_eq!(ini_section(text, "default").unwrap().len(), 2);
        assert!(ini_section(text, "production").is_none());
    }

    #[test]
    fn sts_answers_are_read_from_their_xml() {
        let xml = "<AssumeRoleWithWebIdentityResponse><AssumeRoleWithWebIdentityResult>\
            <Credentials><SessionToken>tok&amp;en</SessionToken><SecretAccessKey>secret</SecretAccessKey>\
            <Expiration>2026-12-07T13:00:00Z</Expiration><AccessKeyId>ASIAEXAMPLE</AccessKeyId>\
            </Credentials></AssumeRoleWithWebIdentityResult></AssumeRoleWithWebIdentityResponse>";

        assert_eq!(
            xml_value(xml, "AccessKeyId").as_deref(),
            Some("ASIAEXAMPLE")
        );
        assert_eq!(xml_value(xml, "SessionToken").as_deref(), Some("tok&en"));
        assert_eq!(xml_value(xml, "Missing"), None);
    }

    #[test]
    fn endpoint_answers_are_read_with_their_expiry() {
        let credentials = endpoint_credentials(
            r#"{"Code":"Success","AccessKeyId":"ASIAEXAMPLE","SecretAccessKey":"secret","Token":"token","Expiration":"2026-12-07T13:00:00Z"}"#,
        )
        .unwrap();

        assert_eq!(credentials.access_key_id(), "ASIAEXAMPLE");
        assert_eq!(credentials.session_token(), Some("token"));
        assert_eq!(
            credentials.expires_at(),
            Some("2026-12-07T13:00:00Z".parse().unwrap())
        );
        assert!(
            endpoint_credentials(
                r#"{"Code":"Failure","Message":"no","AccessKeyId":"","SecretAccessKey":""}"#
            )
            .is_err()
        );
    }

    #[test]
    fn credentials_expiring_soon_are_not_fresh() {
        let now = Timestamp::try_from(SystemTime::now()).unwrap();

        assert!(Credentials::new("a", "b").fresh());
        assert!(
            Credentials::new("a", "b")
                .expiring_at(now + 1.hour())
                .fresh()
        );
        assert!(
            !Credentials::new("a", "b")
                .expiring_at(now + 1.minute())
                .fresh()
        );
    }

    #[test]
    fn the_container_token_goes_only_to_trusted_addresses() {
        assert!(allowed_container_endpoint("http://169.254.170.2/v2/credentials").is_ok());
        assert!(allowed_container_endpoint("http://127.0.0.1:8872/creds").is_ok());
        assert!(allowed_container_endpoint("https://creds.example.com/").is_ok());
        assert!(allowed_container_endpoint("http://creds.example.com/").is_err());
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let credentials = Credentials::new("AKIDEXAMPLE", "very-secret").with_session_token("tok");
        let debug = format!("{credentials:?}");

        assert!(debug.contains("AKIDEXAMPLE"));
        assert!(!debug.contains("very-secret"));
        assert!(!debug.contains("tok\""));
    }
}
