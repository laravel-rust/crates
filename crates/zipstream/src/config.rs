use std::fmt;
use std::str::FromStr;

use laravel::config::{Config, Env};
use laravel::foundation::ServiceProvider;

use crate::Error;

/// How the files in a zip are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// Files are stored as they are. Fastest, and right for files that are already
    /// compressed, such as images, video, and PDFs.
    #[default]
    Store,
    /// Files are compressed with Deflate. Smaller downloads for text, at the cost of CPU time.
    Deflate,
}

impl FromStr for Compression {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "store" | "stored" | "none" => Ok(Self::Store),
            "deflate" => Ok(Self::Deflate),
            _ => Err(Error::InvalidSetting {
                setting: "compression method",
                value: value.to_owned(),
                expected: "`store` or `deflate`",
            }),
        }
    }
}

impl fmt::Display for Compression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Store => "store",
            Self::Deflate => "deflate",
        })
    }
}

/// What happens when two files are added under the same name.
///
/// Names are compared without regard to letter case, because the zip may be opened on a
/// file system that ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Conflict {
    /// Keep the first file and leave out later ones.
    #[default]
    Skip,
    /// Keep the last file added.
    Replace,
    /// Keep every file, numbering later ones: `report.pdf`, `report_1.pdf`, `report_2.pdf`.
    Rename,
}

impl FromStr for Conflict {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "skip" => Ok(Self::Skip),
            "replace" => Ok(Self::Replace),
            "rename" => Ok(Self::Rename),
            _ => Err(Error::InvalidSetting {
                setting: "conflict strategy",
                value: value.to_owned(),
                expected: "`skip`, `replace`, or `rename`",
            }),
        }
    }
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Skip => "skip",
            Self::Replace => "replace",
            Self::Rename => "rename",
        })
    }
}

/// The defaults every zip starts from.
///
/// [`ZipstreamServiceProvider`] reads them from the environment. A zip may override either
/// one for itself with [`Zip::compression`](crate::Zip::compression) and
/// [`Zip::conflicts`](crate::Zip::conflicts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ZipstreamConfig {
    /// How files are stored, from `ZIPSTREAM_COMPRESSION_METHOD`.
    pub compression: Compression,

    /// What happens when two files share a name, from `ZIPSTREAM_CONFLICT_STRATEGY`.
    pub conflicts: Conflict,
}

impl ZipstreamConfig {
    /// Read the defaults from `ZIPSTREAM_COMPRESSION_METHOD` and `ZIPSTREAM_CONFLICT_STRATEGY`.
    ///
    /// An unknown value is recorded on the environment, so the application refuses to start
    /// and names the variable.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        Self {
            compression: env.get("ZIPSTREAM_COMPRESSION_METHOD").unwrap_or_default(),
            conflicts: env.get("ZIPSTREAM_CONFLICT_STRATEGY").unwrap_or_default(),
        }
    }
}

/// Loads the zip defaults from the environment.
///
/// The package works without it: zips are then stored uncompressed and skip files whose name
/// is already taken, unless a zip says otherwise.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZipstreamServiceProvider;

impl ServiceProvider for ZipstreamServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(ZipstreamConfig::from_env(env));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_parse_without_regard_to_case() {
        assert_eq!(
            "Deflate".parse::<Compression>().unwrap(),
            Compression::Deflate
        );
        assert_eq!(
            " store ".parse::<Compression>().unwrap(),
            Compression::Store
        );
        assert_eq!("RENAME".parse::<Conflict>().unwrap(), Conflict::Rename);
        assert_eq!("replace".parse::<Conflict>().unwrap(), Conflict::Replace);
        assert_eq!("skip".parse::<Conflict>().unwrap(), Conflict::Skip);
    }

    #[test]
    fn unknown_settings_say_what_is_accepted() {
        let error = "gzip".parse::<Compression>().unwrap_err().to_string();
        assert_eq!(
            error,
            "`gzip` isn't a valid compression method. Use `store` or `deflate`."
        );

        let error = "overwrite".parse::<Conflict>().unwrap_err().to_string();
        assert!(error.contains("`skip`, `replace`, or `rename`"), "{error}");
    }

    #[test]
    fn the_environment_sets_the_defaults() {
        let env = Env::default();
        assert_eq!(ZipstreamConfig::from_env(&env), ZipstreamConfig::default());

        let env: Env = [
            ("ZIPSTREAM_COMPRESSION_METHOD", "deflate"),
            ("ZIPSTREAM_CONFLICT_STRATEGY", "rename"),
        ]
        .into_iter()
        .collect();

        assert_eq!(
            ZipstreamConfig::from_env(&env),
            ZipstreamConfig {
                compression: Compression::Deflate,
                conflicts: Conflict::Rename,
            }
        );
    }

    #[test]
    fn an_unknown_value_fails_the_environment_check() {
        let env: Env = [("ZIPSTREAM_COMPRESSION_METHOD", "gzip")]
            .into_iter()
            .collect();

        let _ = ZipstreamConfig::from_env(&env);

        let error = env.validate().unwrap_err().to_string();
        assert!(error.contains("ZIPSTREAM_COMPRESSION_METHOD"), "{error}");
    }
}
