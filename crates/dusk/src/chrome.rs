//! Finding Chrome.

use std::path::{Path, PathBuf};

use crate::config::DuskConfig;
use crate::error::{Error, Result};

/// The names Chrome and Chromium go by on `PATH`.
const NAMES: [&str; 6] = [
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "chrome",
    "google-chrome-beta",
];

/// Where Chrome and Chromium are installed when they aren't on `PATH`.
fn locations() -> Vec<PathBuf> {
    let mut locations: Vec<PathBuf> = Vec::new();

    if cfg!(target_os = "macos") {
        for app in [
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
            "Chromium.app/Contents/MacOS/Chromium",
        ] {
            locations.push(Path::new("/Applications").join(app));
            if let Some(home) = std::env::var_os("HOME") {
                locations.push(Path::new(&home).join("Applications").join(app));
            }
        }
    } else if cfg!(windows) {
        for variable in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(root) = std::env::var_os(variable) {
                locations.push(Path::new(&root).join(r"Google\Chrome\Application\chrome.exe"));
                locations.push(Path::new(&root).join(r"Chromium\Application\chrome.exe"));
            }
        }
    } else {
        locations.extend(
            [
                "/opt/google/chrome/chrome",
                "/usr/lib/chromium/chromium",
                "/usr/lib/chromium-browser/chromium-browser",
                "/snap/bin/chromium",
            ]
            .map(PathBuf::from),
        );
    }

    locations
}

/// Whether `path` is a file the current user may run.
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// The Chrome executable that Dusk starts: `DUSK_CHROME_BINARY` when it's set, otherwise the
/// first of `google-chrome`, `google-chrome-stable`, `chromium`, `chromium-browser`, `chrome`
/// and `google-chrome-beta` on `PATH`, otherwise Chrome or Chromium where the operating system
/// usually installs them.
///
/// ```no_run
/// let chrome = laravel_dusk::chrome_binary(&laravel_dusk::DuskConfig::default())?;
/// println!("Dusk starts {}", chrome.display());
/// # Ok::<(), laravel_dusk::Error>(())
/// ```
///
/// # Errors
///
/// Returns [`Error::ChromeMissing`] when `DUSK_CHROME_BINARY` names a file that doesn't exist,
/// and [`Error::ChromeNotFound`] when Chrome isn't in any of the usual places.
pub fn chrome_binary(config: &DuskConfig) -> Result<PathBuf> {
    if let Some(binary) = &config.chrome_binary {
        return if binary.exists() {
            Ok(binary.clone())
        } else {
            Err(Error::ChromeMissing(binary.clone()))
        };
    }

    let suffix = if cfg!(windows) { ".exe" } else { "" };
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            for name in NAMES {
                let candidate = directory.join(format!("{name}{suffix}"));
                if is_executable(&candidate) {
                    return Ok(candidate);
                }
            }
        }
    }

    if let Some(found) = locations()
        .into_iter()
        .find(|location| is_executable(location))
    {
        return Ok(found);
    }

    Err(Error::ChromeNotFound {
        searched: format!(
            "{} on PATH, and in {}",
            NAMES.join(", "),
            locations()
                .iter()
                .map(|location| location.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// Whether the process runs as root, which Chrome only allows without its sandbox.
pub(crate) fn running_as_root() -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;

        // A process's directory in /proc belongs to the process's effective user.
        std::fs::metadata("/proc/self").is_ok_and(|metadata| metadata.uid() == 0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configured_binary_that_doesnt_exist_is_an_error() {
        let config = DuskConfig {
            chrome_binary: Some(PathBuf::from("/nonexistent/chrome")),
            ..DuskConfig::default()
        };

        let error = chrome_binary(&config).unwrap_err();

        assert!(matches!(error, Error::ChromeMissing(_)));
        assert_eq!(
            error.to_string(),
            "DUSK_CHROME_BINARY is `/nonexistent/chrome`, which doesn't exist"
        );
    }

    #[test]
    fn a_configured_binary_is_used_as_it_is() {
        let config = DuskConfig {
            chrome_binary: Some(std::env::current_exe().unwrap()),
            ..DuskConfig::default()
        };

        assert_eq!(
            chrome_binary(&config).unwrap(),
            std::env::current_exe().unwrap()
        );
    }
}
