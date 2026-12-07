//! Where modules' statuses are kept: the [`Activator`] trait, the default [`FileActivator`], which
//! reads and writes `modules_statuses.json`, and [`MemoryActivator`] for tests.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::Error;

/// Stores whether each module is enabled.
///
/// The application asks the activator for every status once, while it starts, and registers the
/// enabled modules. `module:enable`, `module:disable` and `module:delete` change the statuses
/// through it. A module that has no status counts as disabled.
///
/// The default activator is a [`FileActivator`]. To keep statuses somewhere else, implement this
/// trait and pass your activator to [`Modules::activator`](crate::Modules::activator):
///
/// ```
/// use std::collections::BTreeSet;
///
/// use laravel_app_modules::{Activator, Error, Statuses};
///
/// /// Enables the modules named in `ENABLED_MODULES`, such as `Blog,Shop`.
/// struct FromEnvironment {
///     enabled: BTreeSet<String>,
/// }
///
/// impl Activator for FromEnvironment {
///     fn statuses(&self) -> Result<Statuses, Error> {
///         Ok(self.enabled.iter().map(|name| (name.clone(), true)).collect())
///     }
///
///     fn set_status(&self, _module: &str, _enabled: bool) -> Result<(), Error> {
///         Err(Error::Activator("Change ENABLED_MODULES instead.".to_owned()))
///     }
///
///     fn forget(&self, module: &str) -> Result<(), Error> {
///         self.set_status(module, false)
///     }
/// }
/// ```
pub trait Activator: Send + Sync + 'static {
    /// The statuses that are stored. A module without one counts as disabled.
    ///
    /// # Errors
    ///
    /// Fails when the statuses can't be read. The application then doesn't start.
    fn statuses(&self) -> Result<Statuses, Error>;

    /// Store whether the module is enabled.
    ///
    /// # Errors
    ///
    /// Fails when the status can't be stored.
    fn set_status(&self, module: &str, enabled: bool) -> Result<(), Error>;

    /// Forget the module's status, as `module:delete` does.
    ///
    /// # Errors
    ///
    /// Fails when the change can't be stored.
    fn forget(&self, module: &str) -> Result<(), Error>;

    /// Whether a module without a stored status is enabled. It isn't, unless the activator says
    /// otherwise, as [`MemoryActivator::all_enabled`] does.
    fn default_status(&self) -> bool {
        false
    }
}

/// Module statuses, in the order they were stored.
///
/// Names compare without regard to case, as the PHP package's do, so `blog` finds the status of
/// `Blog`. A module that isn't listed is disabled.
///
/// ```
/// use laravel_app_modules::Statuses;
///
/// let mut statuses = Statuses::default();
/// statuses.set("Blog", true);
/// statuses.set("shop", false);
///
/// assert!(statuses.is_enabled("blog"));
/// assert!(!statuses.is_enabled("Shop"));
/// assert!(!statuses.is_enabled("Forum"));
/// assert_eq!(statuses.get("SHOP"), Some(false));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Statuses {
    entries: Vec<(String, bool)>,
}

impl Statuses {
    /// The stored status of the module, or `None` when it has none.
    #[must_use]
    pub fn get(&self, module: &str) -> Option<bool> {
        self.position(module).map(|index| self.entries[index].1)
    }

    /// Whether the module is enabled. A module without a status isn't.
    #[must_use]
    pub fn is_enabled(&self, module: &str) -> bool {
        self.get(module).unwrap_or(false)
    }

    /// Set the module's status. An entry spelled in another case is replaced, so the statuses keep
    /// one entry for each module.
    pub fn set(&mut self, module: &str, enabled: bool) {
        match self.position(module) {
            Some(index) => {
                self.entries[index] = (module.to_owned(), enabled);
                self.entries
                    .retain_mut(|(name, _)| name == module || !name.eq_ignore_ascii_case(module));
            }
            None => self.entries.push((module.to_owned(), enabled)),
        }
    }

    /// Remove every entry of the module, and return whether there was one.
    pub fn remove(&mut self, module: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|(name, _)| !name.eq_ignore_ascii_case(module));
        before != self.entries.len()
    }

    /// The statuses, as stored.
    pub fn iter(&self) -> impl Iterator<Item = (&str, bool)> {
        self.entries
            .iter()
            .map(|(name, enabled)| (name.as_str(), *enabled))
    }

    /// Whether no status is stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Read statuses written as a JSON object of module names and `true` or `false`, as
    /// `modules_statuses.json` holds them. An empty text, and an empty list, hold no statuses.
    ///
    /// # Errors
    ///
    /// Fails with why the text isn't such an object.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }

        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    /// The statuses as pretty JSON, indented with four spaces, as the PHP package writes them.
    #[must_use]
    pub fn to_json(&self) -> String {
        if self.entries.is_empty() {
            return "{}".to_owned();
        }

        let lines: Vec<String> = self
            .entries
            .iter()
            .map(|(name, enabled)| {
                format!("    {}: {enabled}", serde_json::Value::String(name.clone()))
            })
            .collect();
        format!("{{\n{}\n}}", lines.join(",\n"))
    }

    fn position(&self, module: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|(name, _)| name == module)
            .or_else(|| {
                self.entries
                    .iter()
                    .position(|(name, _)| name.eq_ignore_ascii_case(module))
            })
    }
}

impl<S: Into<String>> FromIterator<(S, bool)> for Statuses {
    fn from_iter<I: IntoIterator<Item = (S, bool)>>(iter: I) -> Self {
        let mut statuses = Self::default();
        for (name, enabled) in iter {
            statuses.set(&name.into(), enabled);
        }
        statuses
    }
}

impl<'de> Deserialize<'de> for Statuses {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StatusesVisitor;

        impl<'de> Visitor<'de> for StatusesVisitor {
            type Value = Statuses;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object of module names and true or false")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Statuses, A::Error> {
                let mut statuses = Statuses::default();
                while let Some(name) = map.next_key::<String>()? {
                    let value = map.next_value::<serde_json::Value>()?;
                    let Some(enabled) = value.as_bool() else {
                        return Err(de::Error::custom(format!(
                            "the status of `{name}` is {value}, not true or false"
                        )));
                    };
                    statuses.set(&name, enabled);
                }
                Ok(statuses)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Statuses, A::Error> {
                // PHP writes an empty list for no statuses. A list with items has no names.
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("expected a JSON object, not a list"));
                }
                Ok(Statuses::default())
            }
        }

        deserializer.deserialize_any(StatusesVisitor)
    }
}

/// Keeps statuses in a JSON file, `modules_statuses.json` in the application's directory unless
/// `MODULES_STATUSES_FILE` names another.
///
/// The file has the PHP package's format, so an application moving from PHP keeps its file:
///
/// ```json
/// {
///     "Blog": true,
///     "Shop": false
/// }
/// ```
///
/// A missing or empty file holds no statuses, so every module is disabled. A file that isn't such
/// an object stops the application at startup, instead of being read as empty and overwritten
/// later.
#[derive(Debug, Clone)]
pub struct FileActivator {
    path: PathBuf,
}

impl FileActivator {
    /// An activator that keeps statuses in this file.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file the statuses are kept in.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, statuses: &Statuses) -> Result<(), Error> {
        if let Some(parent) = self
            .path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(Error::io(format!(
                "Couldn't create the directory of {}",
                self.path.display()
            )))?;
        }

        // Write a sibling file and rename it over the old one, so a reader never sees half a file.
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, statuses.to_json())
            .map_err(Error::io(format!("Couldn't write {}", temporary.display())))?;
        fs::rename(&temporary, &self.path).map_err(Error::io(format!(
            "Couldn't replace {}",
            self.path.display()
        )))
    }
}

impl Activator for FileActivator {
    fn statuses(&self) -> Result<Statuses, Error> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Statuses::default());
            }
            Err(error) => {
                return Err(Error::Io {
                    context: format!("Couldn't read {}", self.path.display()),
                    source: error,
                });
            }
        };

        Statuses::from_json(&text).map_err(|reason| Error::InvalidStatuses {
            path: self.path.clone(),
            reason,
        })
    }

    fn set_status(&self, module: &str, enabled: bool) -> Result<(), Error> {
        let mut statuses = self.statuses()?;
        statuses.set(module, enabled);
        self.write(&statuses)
    }

    fn forget(&self, module: &str) -> Result<(), Error> {
        let mut statuses = self.statuses()?;
        if statuses.remove(module) {
            self.write(&statuses)?;
        }
        Ok(())
    }
}

/// Keeps statuses in memory, for tests and for modules' own test applications.
///
/// ```
/// use laravel_app_modules::{Activator, MemoryActivator};
///
/// let activator = MemoryActivator::new([("Blog", true), ("Shop", false)]);
/// activator.set_status("Shop", true)?;
///
/// assert!(activator.statuses()?.is_enabled("Shop"));
/// # Ok::<(), laravel_app_modules::Error>(())
/// ```
#[derive(Debug, Default)]
pub struct MemoryActivator {
    statuses: Mutex<Statuses>,
    all: bool,
}

impl MemoryActivator {
    /// An activator that starts with these statuses.
    pub fn new<S: Into<String>>(statuses: impl IntoIterator<Item = (S, bool)>) -> Self {
        Self {
            statuses: Mutex::new(statuses.into_iter().collect()),
            all: false,
        }
    }

    /// An activator that enables every module, unless a module is disabled through it.
    #[must_use]
    pub fn all_enabled() -> Self {
        Self {
            statuses: Mutex::new(Statuses::default()),
            all: true,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Statuses> {
        self.statuses.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Activator for MemoryActivator {
    fn statuses(&self) -> Result<Statuses, Error> {
        Ok(self.lock().clone())
    }

    fn set_status(&self, module: &str, enabled: bool) -> Result<(), Error> {
        self.lock().set(module, enabled);
        Ok(())
    }

    fn forget(&self, module: &str) -> Result<(), Error> {
        self.lock().remove(module);
        Ok(())
    }

    fn default_status(&self) -> bool {
        self.all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_read_the_php_format() {
        let statuses =
            Statuses::from_json("{\n    \"Blog\": true,\n    \"Shop\": false\n}").unwrap();

        assert_eq!(
            statuses.iter().collect::<Vec<_>>(),
            [("Blog", true), ("Shop", false)]
        );
    }

    #[test]
    fn empty_text_and_empty_lists_hold_no_statuses() {
        assert!(Statuses::from_json("").unwrap().is_empty());
        assert!(Statuses::from_json("  \n").unwrap().is_empty());
        assert!(Statuses::from_json("[]").unwrap().is_empty());
        assert!(Statuses::from_json("{}").unwrap().is_empty());
    }

    #[test]
    fn anything_but_an_object_of_booleans_is_refused() {
        for (text, expected) in [
            ("[\"Blog\"]", "not a list"),
            ("{\"Blog\": 1}", "not true or false"),
            ("{\"Blog\": true", "EOF"),
            ("\"Blog\"", "a JSON object"),
        ] {
            let error = Statuses::from_json(text).unwrap_err();
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    #[test]
    fn statuses_are_written_as_the_php_package_writes_them() {
        let statuses: Statuses = [("Blog", true), ("Shop", false)].into_iter().collect();

        assert_eq!(
            statuses.to_json(),
            "{\n    \"Blog\": true,\n    \"Shop\": false\n}"
        );
        assert_eq!(Statuses::default().to_json(), "{}");
    }

    #[test]
    fn setting_a_status_replaces_other_spellings_of_the_name() {
        let mut statuses =
            Statuses::from_json("{\"blog\": false, \"BLOG\": false, \"Shop\": true}").unwrap();
        statuses.set("Blog", true);

        assert_eq!(
            statuses.iter().collect::<Vec<_>>(),
            [("Blog", true), ("Shop", true)]
        );
    }

    #[test]
    fn the_file_activator_keeps_statuses_in_its_file() {
        let directory =
            std::env::temp_dir().join(format!("app-modules-activator-{}", std::process::id()));
        let path = directory.join("nested/modules_statuses.json");
        let _ = fs::remove_dir_all(&directory);
        let activator = FileActivator::new(&path);

        assert!(activator.statuses().unwrap().is_empty());

        activator.set_status("Blog", true).unwrap();
        activator.set_status("Shop", true).unwrap();
        activator.set_status("shop", false).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n    \"Blog\": true,\n    \"shop\": false\n}"
        );

        activator.forget("BLOG").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n    \"shop\": false\n}"
        );

        fs::write(&path, "{not json").unwrap();
        let error = activator.statuses().unwrap_err().to_string();
        assert!(error.contains("is not valid"), "{error}");
        assert!(activator.set_status("Blog", true).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");

        fs::remove_dir_all(&directory).unwrap();
    }
}
