//! The application's own credentials: a service account's key, Google's application default
//! credentials, or an API key.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use laravel::context::Context;
use serde::Deserialize;

use crate::Error;
use crate::config::SheetsConfig;
use crate::jwt::PrivateKey;

/// What Google Cloud's console downloads as a service account's JSON key, as far as signing in
/// needs it.
#[derive(Clone, Deserialize)]
pub(crate) struct ServiceAccountKey {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    pub(crate) client_email: String,
    pub(crate) private_key: String,
    #[serde(default)]
    pub(crate) private_key_id: Option<String>,
}

/// What `gcloud auth application-default login` keeps: a user's refresh token, with the OAuth
/// client that issued it.
#[derive(Clone, Deserialize)]
pub(crate) struct AuthorizedUser {
    pub(crate) client_id: String,
    pub(crate) client_secret: String,
    pub(crate) refresh_token: String,
}

/// The credentials the configuration names, read and ready to use.
#[derive(Clone)]
pub(crate) enum Configured {
    /// A service account, with its key read.
    ServiceAccount {
        key: Arc<ServiceAccountKey>,
        signer: Arc<PrivateKey>,
    },
    /// A user's refresh token from Google's application default credentials.
    AuthorizedUser(Arc<AuthorizedUser>),
    /// The metadata server of the Google Cloud machine the application runs on.
    Metadata,
    /// An API key, for public spreadsheets.
    ApiKey(String),
}

impl fmt::Debug for Configured {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceAccount { key, .. } => formatter
                .debug_struct("ServiceAccount")
                .field("client_email", &key.client_email)
                .finish_non_exhaustive(),
            Self::AuthorizedUser(user) => formatter
                .debug_struct("AuthorizedUser")
                .field("client_id", &user.client_id)
                .finish_non_exhaustive(),
            Self::Metadata => formatter.write_str("Metadata"),
            Self::ApiKey(_) => formatter.write_str("ApiKey([redacted])"),
        }
    }
}

impl ServiceAccountKey {
    /// Read a service account's JSON key.
    pub(crate) fn from_json(text: &str, source: &str) -> Result<Self, Error> {
        let key: Self = serde_json::from_str(&normalize_json(text)).map_err(|error| {
            Error::InvalidServiceAccount(format!(
                "{source} isn't a service account's JSON key ({error})"
            ))
        })?;

        if let Some(kind) = key
            .kind
            .as_deref()
            .filter(|kind| *kind != "service_account")
        {
            return Err(Error::InvalidServiceAccount(format!(
                "{source} is of type `{kind}`, not `service_account`"
            )));
        }
        if key.client_email.trim().is_empty() {
            return Err(Error::InvalidServiceAccount(format!(
                "{source} has no `client_email`"
            )));
        }

        Ok(key)
    }
}

/// Read the credentials the configuration names.
///
/// With `GOOGLE_SERVICE_ENABLED`, the service account's key comes from
/// `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION`, and without it from Google's application default
/// credentials: `GOOGLE_APPLICATION_CREDENTIALS`, then the Google Cloud CLI's credentials, then
/// the metadata server. Without it, `GOOGLE_DEVELOPER_KEY`. This is the PHP package's order.
pub(crate) fn resolve(config: &SheetsConfig) -> Result<Configured, Error> {
    if config.service_enabled {
        if let Some(location) = config.service_account.as_deref() {
            return service_account(location);
        }
        if let Some(path) = &config.application_credentials {
            return from_file(path, "`GOOGLE_APPLICATION_CREDENTIALS`");
        }
        if let Some(path) = well_known_file(config).filter(|path| path.is_file()) {
            return from_file(
                &path,
                "the Google Cloud CLI's application default credentials",
            );
        }
        return Ok(Configured::Metadata);
    }

    if let Some(key) = &config.developer_key {
        return Ok(Configured::ApiKey(key.clone()));
    }

    let mut message = "set `GOOGLE_SERVICE_ENABLED=true` and `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` for a service account, `GOOGLE_DEVELOPER_KEY` for spreadsheets anyone with the link can view, or give a user's token with `with_token`".to_owned();
    if config.service_account.is_some() {
        message.push_str(
            ". `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION` is set, but `GOOGLE_SERVICE_ENABLED` isn't `true`",
        );
    }
    Err(Error::MissingCredentials(message))
}

/// Check, at boot, that a configured service account key can be read and used, so that a wrong
/// path or a broken key stops the application from starting rather than failing each call.
pub(crate) fn check(config: &SheetsConfig) -> Result<(), Error> {
    if config.service_enabled && config.service_account.is_some() {
        resolve(config)?;
    }
    Ok(())
}

/// The service account in `GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION`: a file's path, or the JSON
/// itself.
fn service_account(location: &str) -> Result<Configured, Error> {
    let location = location.trim();
    let key = if location.starts_with('{') {
        ServiceAccountKey::from_json(location, "`GOOGLE_SERVICE_ACCOUNT_JSON_LOCATION`")?
    } else {
        let path = resolve_path(Path::new(location));
        let text = std::fs::read_to_string(&path).map_err(|error| {
            Error::InvalidServiceAccount(format!("`{}` can't be read ({error})", path.display()))
        })?;
        ServiceAccountKey::from_json(&text, &format!("`{}`", path.display()))?
    };

    signed(key)
}

/// A service account's key, with its private key read.
fn signed(key: ServiceAccountKey) -> Result<Configured, Error> {
    let signer = PrivateKey::from_pem(&key.private_key)?;
    Ok(Configured::ServiceAccount {
        key: Arc::new(key),
        signer: Arc::new(signer),
    })
}

/// The credentials in a file of Google's application default credentials: a service account's
/// key, or a user's refresh token.
fn from_file(path: &Path, source: &str) -> Result<Configured, Error> {
    let path = resolve_path(path);
    let text = std::fs::read_to_string(&path).map_err(|error| {
        Error::InvalidServiceAccount(format!(
            "{source} names `{}`, which can't be read ({error})",
            path.display()
        ))
    })?;
    let described = format!("`{}`", path.display());
    let kind = serde_json::from_str::<serde_json::Value>(&normalize_json(&text))
        .ok()
        .and_then(|json| json["type"].as_str().map(str::to_owned));

    match kind.as_deref() {
        Some("service_account") => signed(ServiceAccountKey::from_json(&text, &described)?),
        Some("authorized_user") => {
            let user: AuthorizedUser =
                serde_json::from_str(&normalize_json(&text)).map_err(|error| {
                    Error::InvalidServiceAccount(format!(
                        "{described} isn't a user's application default credentials ({error})"
                    ))
                })?;
            Ok(Configured::AuthorizedUser(Arc::new(user)))
        }
        Some(other) => Err(Error::InvalidServiceAccount(format!(
            "{described} holds credentials of type `{other}`, which this crate can't use: use a service account's key, or `gcloud auth application-default login`"
        ))),
        None => Err(Error::InvalidServiceAccount(format!(
            "{described} isn't a JSON file of Google credentials with a `type`"
        ))),
    }
}

/// Where `gcloud auth application-default login` keeps the credentials.
pub(crate) fn well_known_file(config: &SheetsConfig) -> Option<PathBuf> {
    let directory = match &config.gcloud_config {
        Some(directory) => directory.clone(),
        None if cfg!(windows) => PathBuf::from(std::env::var_os("APPDATA")?).join("gcloud"),
        None => PathBuf::from(std::env::var_os("HOME")?)
            .join(".config")
            .join("gcloud"),
    };
    Some(directory.join("application_default_credentials.json"))
}

/// A relative path is taken from the application's directory.
fn resolve_path(path: &Path) -> PathBuf {
    if path.is_relative() && Context::current().is_some() {
        laravel::config().app.base_path.join(path)
    } else {
        path.to_path_buf()
    }
}

/// JSON with line breaks inside its strings made valid again: a key pasted into a `.env` value
/// in double quotes has its `\n` turned into real line breaks, which JSON doesn't allow inside
/// a string.
fn normalize_json(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;

    for character in text.chars() {
        if in_string {
            match character {
                _ if escaped => {
                    escaped = false;
                    normalized.push(character);
                }
                '\\' => {
                    escaped = true;
                    normalized.push(character);
                }
                '"' => {
                    in_string = false;
                    normalized.push(character);
                }
                '\n' => normalized.push_str("\\n"),
                '\r' => {}
                _ => normalized.push(character),
            }
        } else {
            if character == '"' {
                in_string = true;
            }
            normalized.push(character);
        }
    }

    normalized
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::jwt::tests::key_json;

    /// A file that holds the text it was made with, removed when it is dropped.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(contents: &str) -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "laravel-google-sheets-api-{}-{}.json",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::write(&path, contents).unwrap();
            Self(path)
        }

        fn path(&self) -> String {
            self.0.display().to_string()
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn enabled(location: &str) -> SheetsConfig {
        SheetsConfig {
            service_enabled: true,
            service_account: Some(location.to_owned()),
            ..SheetsConfig::default()
        }
    }

    #[test]
    fn a_service_account_comes_from_its_key_file_or_its_json() {
        let file = TempFile::new(&key_json());
        for location in [file.path(), key_json()] {
            match resolve(&enabled(&location)).unwrap() {
                Configured::ServiceAccount { key, .. } => {
                    assert_eq!(key.client_email, "sheets-tests@example.test");
                    assert_eq!(key.private_key_id.as_deref(), Some("test-key-1"));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_key_whose_line_breaks_became_real_ones_still_reads() {
        // What a `.env` value in double quotes makes of the key's `\n`.
        let broken = key_json().replace("\\n", "\n");
        assert!(serde_json::from_str::<serde_json::Value>(&broken).is_err());

        assert!(matches!(
            resolve(&enabled(&broken)).unwrap(),
            Configured::ServiceAccount { .. }
        ));
    }

    #[test]
    fn the_php_order_decides_which_credentials_are_used() {
        // The service account wins over the API key.
        let file = TempFile::new(&key_json());
        let both = SheetsConfig {
            developer_key: Some("test-api-key".to_owned()),
            ..enabled(&file.path())
        };
        assert!(matches!(
            resolve(&both).unwrap(),
            Configured::ServiceAccount { .. }
        ));

        let key_only = SheetsConfig {
            developer_key: Some("test-api-key".to_owned()),
            ..SheetsConfig::default()
        };
        assert!(matches!(resolve(&key_only).unwrap(), Configured::ApiKey(_)));

        // Without a key file, the application default credentials, and in the end the
        // metadata server.
        let adc = SheetsConfig {
            service_enabled: true,
            application_credentials: Some(PathBuf::from(file.path())),
            ..SheetsConfig::default()
        };
        assert!(matches!(
            resolve(&adc).unwrap(),
            Configured::ServiceAccount { .. }
        ));
        let nothing = SheetsConfig {
            service_enabled: true,
            gcloud_config: Some(PathBuf::from("/nonexistent/gcloud")),
            ..SheetsConfig::default()
        };
        assert!(matches!(resolve(&nothing).unwrap(), Configured::Metadata));
    }

    #[test]
    fn missing_credentials_say_what_to_set() {
        let message = resolve(&SheetsConfig::default()).unwrap_err().to_string();
        assert!(message.contains("GOOGLE_SERVICE_ENABLED"), "{message}");
        assert!(message.contains("GOOGLE_DEVELOPER_KEY"), "{message}");

        let forgotten = SheetsConfig {
            service_account: Some("storage/app/google-service-account.json".to_owned()),
            ..SheetsConfig::default()
        };
        let message = resolve(&forgotten).unwrap_err().to_string();
        assert!(message.contains("isn't `true`"), "{message}");
    }

    #[test]
    fn a_broken_key_is_refused_without_printing_it() {
        let missing = resolve(&enabled("/nonexistent/key.json")).unwrap_err();
        assert!(missing.to_string().contains("/nonexistent/key.json"));
        assert!(check(&enabled("/nonexistent/key.json")).is_err());

        let other_type = key_json().replace("\"service_account\"", "\"external_account\"");
        let error = resolve(&enabled(&other_type)).unwrap_err().to_string();
        assert!(error.contains("external_account"), "{error}");
        assert!(!error.contains("PRIVATE KEY"), "{error}");

        let not_json = resolve(&enabled("{ not json")).unwrap_err().to_string();
        assert!(not_json.contains("isn't a service account's JSON key"));
    }

    #[test]
    fn the_cli_credentials_are_in_the_cli_configuration() {
        let config = SheetsConfig {
            gcloud_config: Some(PathBuf::from("/etc/gcloud")),
            ..SheetsConfig::default()
        };
        assert_eq!(
            well_known_file(&config).unwrap(),
            Path::new("/etc/gcloud/application_default_credentials.json")
        );
    }
}
