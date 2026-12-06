//! The configuration, read from the environment.

use std::collections::BTreeMap;
use std::time::Duration;

use laravel::config::Env;

use crate::credentials::{CredentialSource, Credentials, DefaultChain};
use crate::definition::TableDefinition;
use crate::error::Error;
use crate::model::Model;

/// What DynamoDB Local and the PHP package's `local` connection sign with. DynamoDB Local
/// accepts any key.
const LOCAL_KEY: &str = "dynamodblocal";
const LOCAL_SECRET: &str = "secret";

/// Where DynamoDB Local listens unless `DYNAMODB_LOCAL_ENDPOINT` says otherwise.
const LOCAL_ENDPOINT: &str = "http://localhost:8000";

/// Every DynamoDB connection, and which of them models use unless they name another.
///
/// [`DynamoDbServiceProvider`](crate::DynamoDbServiceProvider) reads it from the environment.
/// Change it in your application's `with_config` callback:
///
/// ```
/// use laravel_dynamodb::{ConnectionConfig, Credentials, DynamoDbConfig};
///
/// let mut config = DynamoDbConfig::default();
/// config.default = "reporting".to_owned();
/// config.connections.insert(
///     "reporting".to_owned(),
///     ConnectionConfig::new("eu-west-1")
///         .with_credentials(Credentials::new("AKIAIOSFODNN7EXAMPLE", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY")),
/// );
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DynamoDbConfig {
    /// The connection models use unless they name another: `DYNAMODB_CONNECTION`, or `aws`.
    pub default: String,
    /// The connections, by name.
    pub connections: BTreeMap<String, ConnectionConfig>,
    pub(crate) tables: Vec<TableDefinition>,
}

impl Default for DynamoDbConfig {
    fn default() -> Self {
        Self::from_env(&Env::default())
    }
}

impl DynamoDbConfig {
    /// Read the configuration from the environment.
    ///
    /// It has the PHP package's four connections: `aws`, `aws_iam_role`, `local` and `test`.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let region = env
            .get::<String>("DYNAMODB_REGION")
            .or_else(|| env.get("AWS_DEFAULT_REGION"))
            .or_else(|| env.get("AWS_REGION"))
            .unwrap_or_else(|| "us-east-1".to_owned());
        let endpoint = env
            .get::<String>("DYNAMODB_ENDPOINT")
            .or_else(|| env.get("AWS_ENDPOINT_URL_DYNAMODB"));
        let local_endpoint = env
            .get::<String>("DYNAMODB_LOCAL_ENDPOINT")
            .unwrap_or_else(|| LOCAL_ENDPOINT.to_owned());
        let debug = env.get::<bool>("DYNAMODB_DEBUG").unwrap_or(false);
        let prefix = env
            .get::<String>("DYNAMODB_TABLE_PREFIX")
            .unwrap_or_default();
        let timeout = Duration::from_secs_f64(
            env.get::<f64>("DYNAMODB_TIMEOUT")
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                .unwrap_or(10.0),
        );
        let tries = env.get::<u32>("DYNAMODB_TRIES").unwrap_or(3).max(1);
        let chain = DefaultChain::from_env(env);

        let key = env
            .get::<String>("DYNAMODB_KEY")
            .or_else(|| env.get("AWS_ACCESS_KEY_ID"));
        let secret = env
            .get::<String>("DYNAMODB_SECRET")
            .or_else(|| env.get("AWS_SECRET_ACCESS_KEY"));
        let aws_credentials = match (key, secret) {
            (Some(key), Some(secret)) => {
                let mut credentials = Credentials::new(key, secret);
                if let Some(token) = env.get::<String>("AWS_SESSION_TOKEN") {
                    credentials = credentials.with_session_token(token);
                }
                CredentialSource::Static(credentials)
            }
            _ => CredentialSource::Default(chain.clone()),
        };

        let connection =
            |region: &str, endpoint: Option<String>, credentials, debug| ConnectionConfig {
                region: region.to_owned(),
                endpoint,
                credentials,
                table_prefix: prefix.clone(),
                debug,
                timeout,
                tries,
            };
        let local = || CredentialSource::Static(Credentials::new(LOCAL_KEY, LOCAL_SECRET));

        let mut connections = BTreeMap::new();
        connections.insert(
            "aws".to_owned(),
            connection(&region, endpoint.clone(), aws_credentials, debug),
        );
        connections.insert(
            "aws_iam_role".to_owned(),
            connection(&region, endpoint, CredentialSource::Default(chain), debug),
        );
        connections.insert(
            "local".to_owned(),
            connection("stub", Some(local_endpoint.clone()), local(), true),
        );
        connections.insert(
            "test".to_owned(),
            connection("test", Some(local_endpoint), local(), true),
        );

        Self {
            default: env
                .get("DYNAMODB_CONNECTION")
                .unwrap_or_else(|| "aws".to_owned()),
            connections,
            tables: Vec::new(),
        }
    }

    /// The connection with this name, or the default one for `None`.
    ///
    /// # Errors
    ///
    /// Fails when there is no connection with that name.
    pub fn connection(&self, name: Option<&str>) -> Result<&ConnectionConfig, Error> {
        let name = name.unwrap_or(&self.default);

        self.connections
            .get(name)
            .ok_or_else(|| Error::UnknownConnection(name.to_owned()))
    }

    /// Register a model's table, so `dynamodb:migrate` creates it and
    /// [`fake`](crate::fake()) starts with it.
    pub fn table<M: Model>(&mut self) -> &mut Self {
        let definition = TableDefinition::of::<M>();
        if !self.tables.contains(&definition) {
            self.tables.push(definition);
        }
        self
    }

    /// The registered tables, in the order they were registered.
    #[must_use]
    pub fn tables(&self) -> &[TableDefinition] {
        &self.tables
    }
}

/// One DynamoDB connection: where requests go, and what they are signed with.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ConnectionConfig {
    /// The AWS region requests are signed for, such as `eu-west-1`.
    pub region: String,
    /// Where requests go instead of AWS's endpoint for the region, such as DynamoDB Local's
    /// `http://localhost:8000`.
    pub endpoint: Option<String>,
    /// What requests are signed with.
    pub credentials: CredentialSource,
    /// Put before every table name, such as `staging_`.
    pub table_prefix: String,
    /// Log every request at `info` instead of `debug`.
    pub debug: bool,
    /// How long one request may take.
    pub timeout: Duration,
    /// How many times a request is tried when DynamoDB is too busy or fails, or can't be
    /// reached.
    pub tries: u32,
}

impl ConnectionConfig {
    /// A connection to AWS in this region, signed with AWS's default chain of credentials.
    #[must_use]
    pub fn new(region: impl Into<String>) -> Self {
        Self {
            region: region.into(),
            endpoint: None,
            credentials: CredentialSource::Default(DefaultChain::default()),
            table_prefix: String::new(),
            debug: false,
            timeout: Duration::from_secs(10),
            tries: 3,
        }
    }

    /// Send requests here instead of AWS's endpoint for the region.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Sign requests with these credentials.
    #[must_use]
    pub fn with_credentials(mut self, credentials: impl Into<CredentialSource>) -> Self {
        self.credentials = credentials.into();
        self
    }

    /// Put this before every table name.
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.table_prefix = prefix.into();
        self
    }

    /// Where requests go: the endpoint, or AWS's endpoint for the region.
    #[must_use]
    pub fn url(&self) -> String {
        match &self.endpoint {
            Some(endpoint) => endpoint.clone(),
            None if self.region.starts_with("cn-") => {
                format!("https://dynamodb.{}.amazonaws.com.cn", self.region)
            }
            None => format!("https://dynamodb.{}.amazonaws.com", self.region),
        }
    }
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
    fn nothing_set_gives_the_php_packages_connections() {
        let config = DynamoDbConfig::from_env(&env(&[]));

        assert_eq!(config.default, "aws");
        assert_eq!(
            config.connections.keys().collect::<Vec<_>>(),
            ["aws", "aws_iam_role", "local", "test"]
        );

        let aws = config.connection(None).unwrap();
        assert_eq!(aws.region, "us-east-1");
        assert_eq!(aws.url(), "https://dynamodb.us-east-1.amazonaws.com");
        assert!(matches!(aws.credentials, CredentialSource::Default(_)));
        assert!(!aws.debug);
        assert_eq!(aws.tries, 3);
        assert_eq!(aws.timeout, Duration::from_secs(10));

        let local = config.connection(Some("local")).unwrap();
        assert_eq!(local.region, "stub");
        assert_eq!(local.url(), "http://localhost:8000");
        assert_eq!(local.credentials.access_key_id(), Some("dynamodblocal"));
        assert!(local.debug);

        assert_eq!(config.connection(Some("test")).unwrap().region, "test");
    }

    #[test]
    fn the_php_packages_variables_are_read() {
        let config = DynamoDbConfig::from_env(&env(&[
            ("DYNAMODB_CONNECTION", "local"),
            ("DYNAMODB_KEY", "AKIDDYNAMO"),
            ("DYNAMODB_SECRET", "dynamo-secret"),
            ("AWS_SESSION_TOKEN", "session"),
            ("DYNAMODB_REGION", "eu-west-1"),
            ("DYNAMODB_DEBUG", "true"),
            ("DYNAMODB_LOCAL_ENDPOINT", "http://127.0.0.1:8870"),
        ]));

        assert_eq!(config.default, "local");
        let aws = config.connection(Some("aws")).unwrap();
        assert_eq!(aws.region, "eu-west-1");
        assert!(aws.debug);
        let CredentialSource::Static(credentials) = &aws.credentials else {
            panic!("expected static credentials");
        };
        assert_eq!(credentials.access_key_id(), "AKIDDYNAMO");
        assert_eq!(credentials.session_token(), Some("session"));
        assert_eq!(
            config.connection(None).unwrap().url(),
            "http://127.0.0.1:8870"
        );
        assert!(matches!(
            config.connection(Some("aws_iam_role")).unwrap().credentials,
            CredentialSource::Default(_)
        ));
    }

    #[test]
    fn the_frameworks_aws_variables_are_read_when_the_packages_are_not_set() {
        let config = DynamoDbConfig::from_env(&env(&[
            ("AWS_ACCESS_KEY_ID", "AKIDAWS"),
            ("AWS_SECRET_ACCESS_KEY", "aws-secret"),
            ("AWS_DEFAULT_REGION", "ap-southeast-2"),
            ("AWS_ENDPOINT_URL_DYNAMODB", "https://dynamodb.example.test"),
            ("DYNAMODB_TABLE_PREFIX", "staging_"),
            ("DYNAMODB_TIMEOUT", "2.5"),
            ("DYNAMODB_TRIES", "5"),
        ]));
        let aws = config.connection(None).unwrap();

        assert_eq!(aws.credentials.access_key_id(), Some("AKIDAWS"));
        assert_eq!(aws.region, "ap-southeast-2");
        assert_eq!(aws.url(), "https://dynamodb.example.test");
        assert_eq!(aws.table_prefix, "staging_");
        assert_eq!(aws.timeout, Duration::from_millis(2500));
        assert_eq!(aws.tries, 5);
        assert_eq!(
            config.connection(Some("local")).unwrap().table_prefix,
            "staging_"
        );
    }

    #[test]
    fn china_regions_use_their_own_domain() {
        assert_eq!(
            ConnectionConfig::new("cn-north-1").url(),
            "https://dynamodb.cn-north-1.amazonaws.com.cn"
        );
    }

    #[test]
    fn an_unknown_connection_is_an_error() {
        let config = DynamoDbConfig::from_env(&env(&[]));

        assert_eq!(
            config.connection(Some("missing")).unwrap_err(),
            Error::UnknownConnection("missing".to_owned())
        );
    }
}
