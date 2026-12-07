//! Writing generated files, and declaring their modules so that they compile.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::config::GeneratorConfig;

/// The stubs that come with the package, which a file in the configured stubs directory with the
/// same name replaces.
pub(crate) const STUBS: [(&str, &str); 11] = [
    ("model.stub", include_str!("../../stubs/model.stub")),
    ("migration.stub", include_str!("../../stubs/migration.stub")),
    (
        "repository.stub",
        include_str!("../../stubs/repository.stub"),
    ),
    ("eloquent.stub", include_str!("../../stubs/eloquent.stub")),
    ("bindings.stub", include_str!("../../stubs/bindings.stub")),
    ("binding.stub", include_str!("../../stubs/binding.stub")),
    ("criteria.stub", include_str!("../../stubs/criteria.stub")),
    ("presenter.stub", include_str!("../../stubs/presenter.stub")),
    (
        "transformer.stub",
        include_str!("../../stubs/transformer.stub"),
    ),
    ("validator.stub", include_str!("../../stubs/validator.stub")),
    (
        "controller.stub",
        include_str!("../../stubs/controller.stub"),
    ),
];

/// Where generated files go, and how they're written.
#[derive(Debug)]
pub(crate) struct Workspace {
    /// The application's root.
    pub(crate) root: PathBuf,
    pub(crate) config: GeneratorConfig,
    pub(crate) force: bool,
    /// What the run wrote, for the command's output.
    pub(crate) written: Vec<String>,
    /// What each file the run touched held before, or `None` for a file it created, so that a
    /// command that fails part of the way can undo what it wrote.
    originals: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// The directories the run created, outermost first.
    created: Vec<PathBuf>,
}

impl Workspace {
    pub(crate) fn new(root: PathBuf, config: GeneratorConfig, force: bool) -> Self {
        Self {
            root,
            config,
            force,
            written: Vec::new(),
            originals: Vec::new(),
            created: Vec::new(),
        }
    }

    /// The stub `name`: the configured directory's, or the package's.
    pub(crate) fn stub(&self, name: &str) -> Result<String, Error> {
        if let Some(directory) = &self.config.stubs_path {
            let path = self.root.join(directory).join(name);
            if path.is_file() {
                return fs::read_to_string(&path).map_err(|source| Error::Io {
                    action: "read",
                    path,
                    source,
                });
            }
        }
        Ok(STUBS
            .iter()
            .find(|(stub, _)| *stub == name)
            .map(|(_, contents)| (*contents).to_owned())
            .unwrap_or_default())
    }

    /// The directory of the module `module` (such as `repositories` or `http/handlers`), with
    /// the modules of a name below it.
    pub(crate) fn directory(&self, module: &str, modules: &[String]) -> PathBuf {
        let mut path = self.root.join(&self.config.base_path);
        for segment in module.split('/').chain(modules.iter().map(String::as_str)) {
            path.push(segment);
        }
        path
    }

    /// The Rust path of the module `module`, such as `crate::repositories`, with the modules of a
    /// name below it.
    pub(crate) fn module_path(&self, module: &str, modules: &[String]) -> String {
        let mut path = vec!["crate".to_owned()];
        path.extend(self.base_modules());
        path.extend(module.split('/').map(str::to_owned));
        path.extend(modules.iter().cloned());
        path.join("::")
    }

    /// The modules of the base path below `src`, such as `["domain"]` for `src/domain`.
    fn base_modules(&self) -> Vec<String> {
        self.config
            .base_path
            .components()
            .skip(1)
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect()
    }

    /// Checks that the base path is `src` or a directory inside it.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let mut components = self.config.base_path.components();
        let starts_in_src = components
            .next()
            .is_some_and(|first| first.as_os_str() == "src");
        let rest_valid = components.all(|component| {
            let segment = component.as_os_str().to_string_lossy();
            !segment.is_empty()
                && segment.chars().all(|character| {
                    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
                })
        });
        if !starts_in_src || !rest_valid {
            return Err(Error::InvalidSetting {
                setting: "REPOSITORY_GENERATOR_BASE_PATH",
                problem: format!(
                    "`{}` isn't `src` or a module directory inside it",
                    self.config.base_path.display()
                ),
            });
        }
        if !self.root.join("src/lib.rs").is_file() {
            return Err(Error::InvalidSetting {
                setting: "the application",
                problem: format!(
                    "`{}` has no src/lib.rs, which declares the modules the generators write",
                    self.root.display()
                ),
            });
        }
        Ok(())
    }

    /// Writes `contents` to `path` unless it exists and the run isn't forced.
    pub(crate) fn write(&mut self, path: &Path, contents: &str) -> Result<(), Error> {
        if path.exists() && !self.force {
            return Err(Error::FileExists {
                path: self.relative(path),
            });
        }
        self.prepare(path)?;
        fs::write(path, contents).map_err(|source| Error::Io {
            action: "write",
            path: path.to_path_buf(),
            source,
        })?;
        self.written.push(self.relative(path).display().to_string());
        Ok(())
    }

    /// Remembers what `path` holds before the run writes it, and creates its directory.
    fn prepare(&mut self, path: &Path) -> Result<(), Error> {
        if !self.originals.iter().any(|(touched, _)| touched == path) {
            self.originals
                .push((path.to_path_buf(), fs::read(path).ok()));
        }
        let Some(parent) = path.parent() else {
            return Ok(());
        };
        let missing: Vec<PathBuf> = parent
            .ancestors()
            .take_while(|directory| !directory.as_os_str().is_empty() && !directory.exists())
            .map(Path::to_path_buf)
            .collect();
        fs::create_dir_all(parent).map_err(|source| Error::Io {
            action: "create",
            path: parent.to_path_buf(),
            source,
        })?;
        self.created.extend(missing.into_iter().rev());
        Ok(())
    }

    /// Puts every file the run wrote back as it was, and removes the directories it created,
    /// after an error part of the way. Returns whether there was anything to undo.
    pub(crate) fn undo(&mut self) -> bool {
        let undone = !self.originals.is_empty();
        for (path, original) in self.originals.drain(..).rev() {
            let _ = match original {
                Some(contents) => fs::write(&path, contents),
                None => fs::remove_file(&path),
            };
        }
        for directory in self.created.drain(..).rev() {
            let _ = fs::remove_dir(&directory);
        }
        self.written.clear();
        undone
    }

    pub(crate) fn relative(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.root).unwrap_or(path).to_path_buf()
    }

    /// Declares the file module `file` of the directory `directory`, and re-exports `items`
    /// from it, declaring each module up to `src/lib.rs` as needed.
    pub(crate) fn declare(
        &mut self,
        directory: &Path,
        file: &str,
        items: &[&str],
        public: bool,
    ) -> Result<(), Error> {
        let parent = self.module_file(directory)?;
        let mut contents = read(&parent)?;
        let visibility = if public { "pub " } else { "" };
        let mut changed = false;
        if !declares(&contents, file) {
            insert_line(&mut contents, &format!("{visibility}mod {file};"));
            changed = true;
        }
        for item in items {
            if !contents.contains(&format!("pub use {file}::{item};"))
                && !reexports(&contents, file, item)
            {
                insert_line(&mut contents, &format!("pub use {file}::{item};"));
                changed = true;
            }
        }
        if changed {
            self.write_module(&parent, &contents)?;
        }
        Ok(())
    }

    /// The file that declares the modules of `directory`: `directory.rs` when it exists, or
    /// `directory/mod.rs`, which this creates and declares in its own parent; `src/lib.rs` for
    /// `src`.
    fn module_file(&mut self, directory: &Path) -> Result<PathBuf, Error> {
        let src = self.root.join("src");
        if directory == src {
            return Ok(src.join("lib.rs"));
        }
        let sibling = directory.with_extension("rs");
        if sibling.is_file() {
            return Ok(sibling);
        }
        let module = directory.join("mod.rs");
        if !module.exists() {
            self.write_module(&module, "")?;
        }
        if let (Some(parent), Some(name)) = (directory.parent(), directory.file_name()) {
            let name = name.to_string_lossy().into_owned();
            let parent_file = self.module_file(parent)?;
            let mut contents = read(&parent_file)?;
            if !declares(&contents, &name) {
                insert_line(&mut contents, &format!("pub mod {name};"));
                self.write_module(&parent_file, &contents)?;
            }
        }
        Ok(module)
    }

    fn write_module(&mut self, path: &Path, contents: &str) -> Result<(), Error> {
        self.prepare(path)?;
        fs::write(path, contents).map_err(|source| Error::Io {
            action: "write",
            path: path.to_path_buf(),
            source,
        })?;
        let shown = self.relative(path).display().to_string();
        if !self.written.contains(&shown) {
            self.written.push(shown);
        }
        Ok(())
    }

    /// Whether a migration that creates `table` exists, and its path.
    pub(crate) fn migration_for(&self, table: &str) -> Option<PathBuf> {
        let directory = self.root.join("database/migrations");
        let suffix = format!("_create_{table}_table.rs");
        fs::read_dir(directory)
            .ok()?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(&suffix))
            })
    }
}

fn read(path: &Path) -> Result<String, Error> {
    if !path.exists() {
        return Ok(String::new());
    }
    fs::read_to_string(path).map_err(|source| Error::Io {
        action: "read",
        path: path.to_path_buf(),
        source,
    })
}

/// Whether `contents` declares the module `name`.
pub(crate) fn declares(contents: &str, name: &str) -> bool {
    contents.lines().any(|line| {
        let line = line.trim();
        let line = line
            .strip_prefix("pub(crate) ")
            .or_else(|| line.strip_prefix("pub "))
            .unwrap_or(line);
        line.strip_prefix("mod ")
            .map(|rest| rest.trim_end_matches(';').trim_end_matches('{').trim())
            .is_some_and(|module| module == name)
    })
}

/// Whether `contents` re-exports `item` from `module` in a `pub use module::{..}` list.
fn reexports(contents: &str, module: &str, item: &str) -> bool {
    let prefix = format!("pub use {module}::{{");
    contents.lines().any(|line| {
        line.trim().strip_prefix(&prefix).is_some_and(|rest| {
            rest.trim_end_matches("};")
                .split(',')
                .any(|listed| listed.trim() == item)
        })
    })
}

/// Adds a `mod` or `pub use` line to a module file: after the file's last line of the same
/// kind, or, for the first `pub use`, after its `mod` lines and a blank line. A file with
/// neither gets the line at its end.
fn insert_line(contents: &mut String, line: &str) {
    let is_mod = |text: &str| {
        let text = text
            .strip_prefix("pub(crate) ")
            .or_else(|| text.strip_prefix("pub "))
            .unwrap_or(text);
        text.starts_with("mod ") && text.ends_with(';')
    };
    let is_use = |text: &str| text.starts_with("pub use ") && text.ends_with(';');
    let lines: Vec<&str> = contents.lines().collect();
    let last = |kind: &dyn Fn(&str) -> bool| lines.iter().rposition(|text| kind(text.trim_end()));
    let (after, blank) = if is_mod(line) {
        (last(&is_mod), false)
    } else {
        match last(&is_use) {
            Some(position) => (Some(position), false),
            None => (last(&is_mod), true),
        }
    };
    let Some(after) = after else {
        push_line(contents, line);
        return;
    };
    let mut updated: Vec<&str> = lines[..=after].to_vec();
    if blank {
        updated.push("");
    }
    updated.push(line);
    if blank
        && lines
            .get(after + 1)
            .is_some_and(|next| !next.trim().is_empty())
    {
        updated.push("");
    }
    updated.extend_from_slice(&lines[after + 1..]);
    *contents = updated.join("\n");
    contents.push('\n');
}

fn push_line(contents: &mut String, line: &str) {
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents.push_str(line);
    contents.push('\n');
}

/// Replaces each `$KEY$` of `stub` with its value.
pub(crate) fn render(stub: &str, replacements: &[(&str, String)]) -> String {
    let mut rendered = stub.to_owned();
    for (key, value) in replacements {
        rendered = rendered.replace(&format!("${key}$"), value);
    }
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_declarations_are_found() {
        let contents =
            "pub mod models;\nmod console;\npub(crate) mod seeders;\npub mod http {\n}\n";
        assert!(declares(contents, "models"));
        assert!(declares(contents, "console"));
        assert!(declares(contents, "seeders"));
        assert!(declares(contents, "http"));
        assert!(!declares(contents, "model"));
        assert!(reexports(
            "pub use post::{Post, PostStatus};\n",
            "post",
            "PostStatus"
        ));
        assert!(!reexports("pub use post::{Post};\n", "post", "Status"));
    }

    #[test]
    fn lines_go_beside_lines_of_their_kind() {
        let insert = |contents: &str, lines: &[&str]| {
            let mut contents = contents.to_owned();
            for line in lines {
                insert_line(&mut contents, line);
            }
            contents
        };
        assert_eq!(
            insert(
                "mod user;\n\npub use user::User;\n",
                &["mod post;", "pub use post::Post;"]
            ),
            "mod user;\nmod post;\n\npub use user::User;\npub use post::Post;\n"
        );
        assert_eq!(
            insert(
                "mod app;\n#[path = \"x.rs\"]\npub mod seeders;\n\npub use app::configure;\n",
                &["pub mod repositories;"]
            ),
            "mod app;\n#[path = \"x.rs\"]\npub mod seeders;\npub mod repositories;\n\npub use app::configure;\n"
        );
        assert_eq!(
            insert("", &["mod post;", "pub use post::Post;"]),
            "mod post;\n\npub use post::Post;\n"
        );
        assert_eq!(
            insert("mod post;\nfn helper() {}\n", &["pub use post::Post;"]),
            "mod post;\n\npub use post::Post;\n\nfn helper() {}\n"
        );
        assert_eq!(
            insert(
                "//! Handlers.\n\nmod tests {\n    mod inner;\n}\n",
                &["pub mod posts;"]
            ),
            "//! Handlers.\n\nmod tests {\n    mod inner;\n}\npub mod posts;\n"
        );
    }

    #[test]
    fn stubs_render() {
        assert_eq!(
            render("struct $CLASS$Repository;", &[("CLASS", "Post".to_owned())]),
            "struct PostRepository;"
        );
        for (name, contents) in STUBS {
            assert!(!contents.is_empty(), "{name}");
        }
    }
}
