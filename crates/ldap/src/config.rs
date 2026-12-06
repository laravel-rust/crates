//! The configuration, read from the environment.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use laravel::config::Env;

use crate::entry::Entry;
use crate::query::Query;

/// The name of the connection when only one is configured.
pub(crate) const DEFAULT_CONNECTION: &str = "default";

/// The port of plain LDAP and of StartTLS.
const LDAP_PORT: u16 = 389;
/// The port of LDAP over TLS (`ldaps://`).
const LDAPS_PORT: u16 = 636;

/// A check that a user must pass to sign in, after their password was accepted.
pub(crate) type Rule =
    Arc<dyn Fn(Entry) -> Pin<Box<dyn Future<Output = laravel::Result<bool>> + Send>> + Send + Sync>;

/// A change to the query that finds the user who signs in.
pub(crate) type Scope = Arc<dyn Fn(Query) -> Query + Send + Sync>;

/// The directories the application talks to, and how users sign in against them.
///
/// [`LdapServiceProvider`](crate::LdapServiceProvider) reads it from the environment. Change it
/// in your application's `with_config` callback, which runs after the provider:
///
/// ```
/// use laravel_ldap::{ConnectionConfig, LdapConfig};
///
/// let mut config = LdapConfig::default();
/// config.connections.insert(
///     "archive".to_owned(),
///     ConnectionConfig::new("ldap.archive.example.com", "dc=archive,dc=example,dc=com"),
/// );
/// config.auth.login_attribute = "uid".to_owned();
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct LdapConfig {
    /// The connection used when none is named: `LDAP_CONNECTION`, or else the first of
    /// `LDAP_CONNECTIONS`, or `default`.
    pub default: String,
    /// The connections, by name.
    pub connections: BTreeMap<String, ConnectionConfig>,
    /// Whether connections, binds and sign-ins are written to the application's log:
    /// `LDAP_LOGGING`.
    pub logging: bool,
    /// How users sign in.
    pub auth: AuthConfig,
}

impl Default for LdapConfig {
    fn default() -> Self {
        let mut connections = BTreeMap::new();
        connections.insert(DEFAULT_CONNECTION.to_owned(), ConnectionConfig::default());

        Self {
            default: DEFAULT_CONNECTION.to_owned(),
            connections,
            logging: true,
            auth: AuthConfig::default(),
        }
    }
}

impl fmt::Debug for LdapConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LdapConfig")
            .field("default", &self.default)
            .field("connections", &self.connections)
            .field("logging", &self.logging)
            .field("auth", &self.auth)
            .finish()
    }
}

impl LdapConfig {
    /// Read the configuration from the `LDAP_*` variables.
    ///
    /// With `LDAP_CONNECTIONS` set to a list of names, each connection reads its own
    /// variables, as `LDAP_ALPHA_HOSTS` for a connection named `alpha`. Otherwise there is one
    /// connection, named `default`, read from `LDAP_HOST`, `LDAP_USERNAME` and the rest.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let names = list(env, "LDAP_CONNECTIONS");
        let defaults = Self::default();
        let named = env.get::<String>("LDAP_CONNECTION");

        let (default, connections) = if names.is_empty() {
            // One connection, which takes the name `LDAP_CONNECTION` gives it.
            let name = named.unwrap_or_else(|| DEFAULT_CONNECTION.to_owned());
            let mut connections = BTreeMap::new();
            connections.insert(name.clone(), ConnectionConfig::from_env(env, "LDAP_"));
            (name, connections)
        } else {
            let connections = names
                .iter()
                .map(|name| {
                    let prefix = format!("LDAP_{}_", name.to_uppercase().replace('-', "_"));
                    (name.clone(), ConnectionConfig::from_env(env, &prefix))
                })
                .collect();
            (named.unwrap_or_else(|| names[0].clone()), connections)
        };

        let mut auth = AuthConfig::default();
        if let Some(attribute) = env.get::<String>("LDAP_LOGIN_ATTRIBUTE") {
            auth.login_attribute = attribute;
        }
        if let Some(field) = env.get::<String>("LDAP_LOGIN_FIELD") {
            auth.login_field = Some(field);
        }

        Self {
            default,
            connections,
            logging: env.get("LDAP_LOGGING").unwrap_or(defaults.logging),
            auth,
        }
    }
}

/// How to reach one directory, and who to bind as.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConnectionConfig {
    /// The servers, tried in order until one answers.
    pub hosts: Vec<String>,
    /// The port. `389` by default, and `636` with `use_tls`.
    pub port: u16,
    /// Where searches start, and what `{base}` stands for in a DN.
    pub base_dn: String,
    /// The DN the connection binds as. Active Directory also takes `user@domain` and
    /// `DOMAIN\user`. Left unset, the connection binds anonymously.
    pub username: Option<String>,
    /// The password of `username`.
    pub password: Option<String>,
    /// Connect with LDAP over TLS (`ldaps://`).
    pub use_tls: bool,
    /// Connect with plain LDAP and switch to TLS with StartTLS before binding.
    pub use_starttls: bool,
    /// How long connecting, and each operation, may take.
    pub timeout: Duration,
    /// A PEM file with the certificates of the authorities that signed the servers'
    /// certificates. Left unset, the operating system's are used.
    pub ca_cert: Option<PathBuf>,
    /// Accept any certificate the server presents. For development only: it makes TLS
    /// useless against anyone who can intercept the connection.
    pub tls_insecure: bool,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            hosts: vec!["127.0.0.1".to_owned()],
            port: LDAP_PORT,
            base_dn: String::new(),
            username: None,
            password: None,
            use_tls: false,
            use_starttls: false,
            timeout: Duration::from_secs(5),
            ca_cert: None,
            tls_insecure: false,
        }
    }
}

impl fmt::Debug for ConnectionConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectionConfig")
            .field("hosts", &self.hosts)
            .field("port", &self.port)
            .field("base_dn", &self.base_dn)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[FILTERED]"))
            .field("use_tls", &self.use_tls)
            .field("use_starttls", &self.use_starttls)
            .field("timeout", &self.timeout)
            .field("ca_cert", &self.ca_cert)
            .field("tls_insecure", &self.tls_insecure)
            .finish()
    }
}

impl ConnectionConfig {
    /// A connection to `host` with searches starting at `base_dn`, binding anonymously.
    #[must_use]
    pub fn new(host: impl Into<String>, base_dn: impl Into<String>) -> Self {
        Self {
            hosts: vec![host.into()],
            base_dn: base_dn.into(),
            ..Self::default()
        }
    }

    /// Bind as this DN with this password.
    #[must_use]
    pub fn credentials(mut self, username: impl Into<String>, password: impl Into<String>) -> Self {
        self.username = Some(username.into());
        self.password = Some(password.into());
        self
    }

    /// Read one connection from the variables that start with `prefix`.
    fn from_env(env: &Env, prefix: &str) -> Self {
        let defaults = Self::default();
        let var = |name: &str| format!("{prefix}{name}");

        let mut hosts = list(env, &var("HOSTS"));
        if hosts.is_empty() {
            hosts = list(env, &var("HOST"));
        }
        if hosts.is_empty() {
            hosts = defaults.hosts.clone();
        }

        let use_tls = env.get(&var("TLS")).unwrap_or(false);
        let port = match env.get::<u16>(&var("PORT")) {
            // As in the PHP package, TLS on the plain LDAP port means the TLS port.
            Some(LDAP_PORT) | None if use_tls => LDAPS_PORT,
            Some(port) => port,
            None => LDAP_PORT,
        };

        let require_cert = env
            .get::<String>(&var("OPT_X_TLS_REQUIRE_CERT"))
            .map(|value| value.to_lowercase());

        Self {
            hosts,
            port,
            base_dn: env.get(&var("BASE_DN")).unwrap_or_default(),
            username: env.get(&var("USERNAME")),
            password: env.get(&var("PASSWORD")),
            use_tls,
            use_starttls: env.get(&var("STARTTLS")).unwrap_or(false),
            timeout: env
                .get::<u64>(&var("TIMEOUT"))
                .filter(|seconds| *seconds > 0)
                .map_or(defaults.timeout, Duration::from_secs),
            ca_cert: env
                .get::<String>(&var("TLS_CA_CERT"))
                .or_else(|| env.get(&var("OPT_X_TLS_CACERTFILE")))
                .map(PathBuf::from),
            tls_insecure: env
                .get(&var("TLS_INSECURE"))
                .unwrap_or(matches!(require_cert.as_deref(), Some("never" | "allow"))),
        }
    }

    /// The scheme the hosts are reached with.
    pub(crate) const fn scheme(&self) -> &'static str {
        if self.use_tls { "ldaps" } else { "ldap" }
    }

    /// The URL of one of the hosts.
    pub(crate) fn url(&self, host: &str) -> String {
        let host = host.trim();
        // An IPv6 address needs brackets in a URL.
        if host.contains(':') && !host.starts_with('[') {
            format!("{}://[{host}]:{}", self.scheme(), self.port)
        } else {
            format!("{}://{host}:{}", self.scheme(), self.port)
        }
    }

    /// Whether connections go over TLS, one way or the other.
    pub(crate) const fn is_secure(&self) -> bool {
        self.use_tls || self.use_starttls
    }
}

/// How users sign in against the directory.
#[derive(Clone)]
#[non_exhaustive]
pub struct AuthConfig {
    /// The attribute the login a user types is looked up by, such as `mail`, `uid`,
    /// `sAMAccountName` or `userPrincipalName`: `LDAP_LOGIN_ATTRIBUTE`, `mail` by default.
    pub login_attribute: String,
    /// The form field a failed sign-in puts its message on: `LDAP_LOGIN_FIELD`. Left unset,
    /// it is the user type's `LOGIN_FIELD`, which is `email` unless the type says otherwise.
    pub login_field: Option<String>,
    /// Whether a sign-in that Active Directory refuses for a reason other than a wrong
    /// password says why, such as *Your password has expired.* Off by default, because it
    /// tells whoever tries a password that the account exists.
    pub explain_failures: bool,
    pub(crate) scopes: Vec<Scope>,
    pub(crate) rules: Vec<Rule>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            login_attribute: "mail".to_owned(),
            login_field: None,
            explain_failures: false,
            scopes: Vec::new(),
            rules: Vec::new(),
        }
    }
}

impl fmt::Debug for AuthConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthConfig")
            .field("login_attribute", &self.login_attribute)
            .field("login_field", &self.login_field)
            .field("explain_failures", &self.explain_failures)
            .field("scopes", &self.scopes.len())
            .field("rules", &self.rules.len())
            .finish()
    }
}

impl AuthConfig {
    /// Narrow down who can sign in, by changing the query that finds them. Only users the
    /// query finds can sign in, and a signed-in user the query no longer finds is signed out
    /// on their next request.
    ///
    /// ```
    /// use laravel_ldap::{LdapConfig, attr};
    ///
    /// let mut config = LdapConfig::default();
    /// config
    ///     .auth
    ///     .scope(|query| query.within("ou=People,{base}"))
    ///     .scope(|query| query.filter(attr("employeeType").ne("contractor")));
    /// ```
    pub fn scope(&mut self, scope: impl Fn(Query) -> Query + Send + Sync + 'static) -> &mut Self {
        self.scopes.push(Arc::new(scope));
        self
    }

    /// Add a check that a user must pass to sign in. It runs after the directory accepted
    /// their password, with the user's entry, and lets them in by returning `true`.
    ///
    /// ```
    /// use laravel_ldap::{Entry, LdapConfig};
    ///
    /// let mut config = LdapConfig::default();
    /// config.auth.rule(|user: Entry| async move {
    ///     Ok(user.has_value("employeeType", "staff"))
    /// });
    /// ```
    pub fn rule<F, Fut>(&mut self, rule: F) -> &mut Self
    where
        F: Fn(Entry) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<bool>> + Send + 'static,
    {
        self.rules
            .push(Arc::new(move |entry| Box::pin(rule(entry)) as Pin<Box<_>>));
        self
    }

    /// Only let in members of this group, directly or through groups inside it. `{base}` in the
    /// DN stands for the connection's base DN.
    ///
    /// ```
    /// use laravel_ldap::LdapConfig;
    ///
    /// let mut config = LdapConfig::default();
    /// config.auth.only_members_of("cn=staff,ou=Groups,{base}");
    /// ```
    pub fn only_members_of(&mut self, group: impl Into<String>) -> &mut Self {
        let group = group.into();
        self.rule(move |user| {
            let group = group.clone();
            async move { Ok(crate::membership::is_member(&user, &group).await?) }
        })
    }
}

/// A comma-separated variable as a list, without empty entries.
fn list(env: &Env, key: &str) -> Vec<String> {
    env.get::<String>(key)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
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
    fn nothing_set_gives_one_anonymous_connection_to_this_machine() {
        let config = LdapConfig::from_env(&env(&[]));

        assert_eq!(config.default, "default");
        assert!(config.logging);
        assert_eq!(config.auth.login_attribute, "mail");
        assert_eq!(config.connections.len(), 1);

        let connection = &config.connections["default"];
        assert_eq!(connection.hosts, ["127.0.0.1"]);
        assert_eq!(connection.port, 389);
        assert_eq!(connection.base_dn, "");
        assert_eq!(connection.username, None);
        assert_eq!(connection.password, None);
        assert!(!connection.use_tls);
        assert!(!connection.use_starttls);
        assert_eq!(connection.timeout, Duration::from_secs(5));
        assert_eq!(connection.url("127.0.0.1"), "ldap://127.0.0.1:389");
    }

    #[test]
    fn one_connection_reads_the_php_packages_variables() {
        let config = LdapConfig::from_env(&env(&[
            ("LDAP_LOGGING", "false"),
            ("LDAP_HOST", "ldap1.example.com, ldap2.example.com"),
            ("LDAP_USERNAME", "cn=admin,dc=example,dc=com"),
            ("LDAP_PASSWORD", "secret"),
            ("LDAP_PORT", "10389"),
            ("LDAP_BASE_DN", "dc=example,dc=com"),
            ("LDAP_TIMEOUT", "2"),
            ("LDAP_STARTTLS", "true"),
            ("LDAP_TLS_CA_CERT", "/etc/ssl/ldap-ca.pem"),
            ("LDAP_LOGIN_ATTRIBUTE", "uid"),
            ("LDAP_LOGIN_FIELD", "username"),
        ]));

        assert!(!config.logging);
        assert_eq!(config.auth.login_attribute, "uid");
        assert_eq!(config.auth.login_field.as_deref(), Some("username"));
        let connection = &config.connections["default"];
        assert_eq!(connection.hosts, ["ldap1.example.com", "ldap2.example.com"]);
        assert_eq!(
            connection.username.as_deref(),
            Some("cn=admin,dc=example,dc=com")
        );
        assert_eq!(connection.password.as_deref(), Some("secret"));
        assert_eq!(connection.port, 10389);
        assert_eq!(connection.base_dn, "dc=example,dc=com");
        assert_eq!(connection.timeout, Duration::from_secs(2));
        assert!(connection.use_starttls);
        assert_eq!(
            connection.ca_cert,
            Some(PathBuf::from("/etc/ssl/ldap-ca.pem"))
        );
        assert!(!connection.tls_insecure);
    }

    #[test]
    fn tls_uses_the_tls_port() {
        let config = LdapConfig::from_env(&env(&[("LDAP_TLS", "true")]));
        assert_eq!(config.connections["default"].port, 636);
        assert_eq!(
            config.connections["default"].url("dc1.example.com"),
            "ldaps://dc1.example.com:636"
        );

        let config = LdapConfig::from_env(&env(&[("LDAP_TLS", "true"), ("LDAP_PORT", "389")]));
        assert_eq!(config.connections["default"].port, 636);

        let config = LdapConfig::from_env(&env(&[("LDAP_TLS", "true"), ("LDAP_PORT", "10636")]));
        assert_eq!(config.connections["default"].port, 10636);
    }

    #[test]
    fn several_connections_read_their_own_variables() {
        let config = LdapConfig::from_env(&env(&[
            ("LDAP_CONNECTIONS", "alpha, bravo"),
            ("LDAP_CONNECTION", "bravo"),
            ("LDAP_ALPHA_HOSTS", "10.0.0.1,10.0.0.2"),
            ("LDAP_ALPHA_BASE_DN", "dc=alpha,dc=com"),
            ("LDAP_ALPHA_USERNAME", "cn=admin,dc=alpha,dc=com"),
            ("LDAP_ALPHA_PASSWORD", "a-secret"),
            ("LDAP_BRAVO_HOSTS", "11.0.0.1"),
            ("LDAP_BRAVO_BASE_DN", "dc=bravo,dc=com"),
            ("LDAP_BRAVO_TLS", "true"),
            ("LDAP_BRAVO_OPT_X_TLS_CACERTFILE", "/etc/bravo-ca.pem"),
            ("LDAP_BRAVO_OPT_X_TLS_REQUIRE_CERT", "never"),
        ]));

        assert_eq!(config.default, "bravo");
        assert_eq!(
            config.connections.keys().collect::<Vec<_>>(),
            ["alpha", "bravo"]
        );

        let alpha = &config.connections["alpha"];
        assert_eq!(alpha.hosts, ["10.0.0.1", "10.0.0.2"]);
        assert_eq!(alpha.base_dn, "dc=alpha,dc=com");
        assert_eq!(alpha.password.as_deref(), Some("a-secret"));
        assert_eq!(alpha.port, 389);

        let bravo = &config.connections["bravo"];
        assert!(bravo.use_tls);
        assert_eq!(bravo.port, 636);
        assert_eq!(bravo.ca_cert, Some(PathBuf::from("/etc/bravo-ca.pem")));
        assert!(bravo.tls_insecure);
    }

    #[test]
    fn the_first_listed_connection_is_the_default_unless_one_is_named() {
        let config = LdapConfig::from_env(&env(&[("LDAP_CONNECTIONS", "alpha,bravo")]));

        assert_eq!(config.default, "alpha");
    }

    #[test]
    fn one_connection_takes_the_name_it_is_given() {
        let config = LdapConfig::from_env(&env(&[("LDAP_CONNECTION", "corp")]));

        assert_eq!(config.default, "corp");
        assert_eq!(config.connections.keys().collect::<Vec<_>>(), ["corp"]);
    }

    #[test]
    fn ipv6_hosts_are_bracketed() {
        assert_eq!(ConnectionConfig::default().url("::1"), "ldap://[::1]:389");
    }

    #[test]
    fn passwords_stay_out_of_debug_output() {
        let config = ConnectionConfig::new("ldap.example.com", "dc=example,dc=com")
            .credentials("cn=admin,dc=example,dc=com", "hunter2");

        let debug = format!("{config:?}");
        assert!(!debug.contains("hunter2"));
        assert!(debug.contains("[FILTERED]"));
    }
}
