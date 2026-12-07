//! Writing the files of modules: their crates, the application's manifest and module list, and
//! the files generators make.

pub(crate) mod cargo;
pub(crate) mod source;
pub(crate) mod stub;

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::Error;

/// Writes files, refusing to replace one unless forced, and remembers what it wrote.
#[derive(Debug, Default)]
pub(crate) struct Files {
    force: bool,
    written: Vec<PathBuf>,
}

impl Files {
    pub fn new(force: bool) -> Self {
        Self {
            force,
            written: Vec::new(),
        }
    }

    /// Fail when the file exists and the command wasn't forced.
    pub fn check(&self, path: &Path) -> Result<(), Error> {
        if path.exists() && !self.force {
            return Err(Error::FileExists(path.to_path_buf()));
        }
        Ok(())
    }

    /// Write a new file, making its directory.
    pub fn create(&mut self, path: &Path, contents: &str) -> Result<(), Error> {
        self.check(path)?;
        write(path, contents)?;
        self.written.push(path.to_path_buf());
        Ok(())
    }

    /// Change a file, or create it from empty text, and write it when it changed.
    pub fn update(
        &mut self,
        path: &Path,
        change: impl FnOnce(&str) -> Result<String, Error>,
    ) -> Result<(), Error> {
        let before = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(Error::Io {
                    context: format!("Couldn't read {}", path.display()),
                    source: error,
                });
            }
        };
        let after = change(&before)?;
        if after != before {
            write(path, &after)?;
            if !self.written.iter().any(|written| written == path) {
                self.written.push(path.to_path_buf());
            }
        }
        Ok(())
    }

    /// The files written, in order.
    pub fn written(&self) -> &[PathBuf] {
        &self.written
    }
}

/// Write a file, making its directory.
pub(crate) fn write(path: &Path, contents: &str) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(Error::io(format!("Couldn't create {}", parent.display())))?;
    }
    fs::write(path, contents).map_err(Error::io(format!("Couldn't write {}", path.display())))
}

/// `path` as an absolute path without `.` parts, with symbolic links resolved when it exists. The
/// application's base path is `.` unless `APP_BASE_PATH` says otherwise, while a module's
/// directory is the absolute one Cargo compiled it from, so paths are compared this way.
pub(crate) fn absolute(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_or_else(|_| path.to_path_buf(), |directory| directory.join(path))
    };
    joined
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect()
}

/// `path` relative to `base` when it's inside it, for messages. `base` is absolute.
pub(crate) fn relative(path: &Path, base: &Path) -> String {
    let path = absolute(path);
    path.strip_prefix(base)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// A path relative to `base`, with forward slashes, for Cargo.toml. `base` is absolute.
pub(crate) fn manifest_path(path: &Path, base: &Path) -> Result<String, Error> {
    let path = absolute(path);
    let relative = path.strip_prefix(base).map_err(|_| {
        Error::Scaffold(format!(
            "The modules directory {} isn't inside the application's directory {}.",
            path.display(),
            base.display()
        ))
    })?;
    Ok(relative.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_become_absolute_without_dot_parts() {
        let current = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();

        assert_eq!(absolute(Path::new(".")), current);
        assert_eq!(
            absolute(Path::new("./no-such-directory/modules")),
            current.join("no-such-directory/modules")
        );
        assert_eq!(
            relative(Path::new("./no-such-directory/modules/blog"), &current),
            "no-such-directory/modules/blog"
        );
        assert_eq!(
            manifest_path(Path::new("./modules/blog"), &current).unwrap(),
            "modules/blog"
        );
        assert!(manifest_path(Path::new("/elsewhere/blog"), &current).is_err());
    }
}
