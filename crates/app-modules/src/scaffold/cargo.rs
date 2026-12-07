//! Changes to the application's `Cargo.toml` that add and remove module crates.

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value};

use crate::Error;

/// The crates every module depends on through the workspace.
const SHARED: [&str; 2] = ["laravel-rust", "laravel-app-modules"];

/// The application's manifest, parsed for editing.
pub(crate) struct Manifest {
    document: DocumentMut,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let document: DocumentMut = text.parse().map_err(|error| {
            Error::Scaffold(format!(
                "The application's Cargo.toml can't be read: {error}"
            ))
        })?;
        if !document.contains_table("package") {
            return Err(Error::Scaffold(
                "The application's Cargo.toml has no [package]. Run the command from the application's directory."
                    .to_owned(),
            ));
        }
        Ok(Self { document })
    }

    /// The package's name.
    pub fn package_name(&self) -> Option<&str> {
        self.document.get("package")?.get("name")?.as_str()
    }

    /// The names the application's dependencies are known by in Rust, such as `serde_json`.
    pub fn dependency_names(&self) -> Vec<String> {
        ["dependencies", "dev-dependencies", "build-dependencies"]
            .into_iter()
            .filter_map(|section| self.document.get(section)?.as_table_like())
            .flat_map(|table| {
                table
                    .iter()
                    .map(|(key, _)| key.replace('-', "_"))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Whether `[dependencies]` has the package at this path, as a module made before.
    pub fn depends_on_path(&self, package: &str, path: &str) -> bool {
        self.document
            .get("dependencies")
            .and_then(Item::as_table_like)
            .and_then(|table| table.get(package))
            .and_then(|entry| entry.get("path"))
            .and_then(Item::as_str)
            .is_some_and(|existing| existing.trim_end_matches('/') == path)
    }

    /// Make the application a workspace with the module as a member, share the framework and this
    /// crate with it through `[workspace.dependencies]`, and depend on it. Running it again changes
    /// nothing.
    pub fn add_module(&mut self, package: &str, directory: &str) -> Result<(), Error> {
        let shared: Vec<(&str, Item)> = SHARED
            .into_iter()
            .map(|name| Ok((name, self.shared_dependency(name)?)))
            .collect::<Result<_, Error>>()?;

        let workspace = table(&mut self.document, "workspace")?;
        let members = workspace
            .entry("members")
            .or_insert_with(|| Item::Value(Value::Array(Array::new())))
            .as_array_mut()
            .ok_or_else(|| {
                Error::Scaffold("`workspace.members` in Cargo.toml isn't a list".to_owned())
            })?;
        if !members
            .iter()
            .any(|member| member.as_str() == Some(directory))
        {
            members.push(directory);
        }

        let dependencies = workspace
            .entry("dependencies")
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| {
                Error::Scaffold("`workspace.dependencies` in Cargo.toml isn't a table".to_owned())
            })?;
        for (name, item) in shared {
            if !dependencies.contains_key(name) {
                dependencies.insert(name, item);
            }
        }

        let dependencies = table(&mut self.document, "dependencies")?;
        let mut path = InlineTable::new();
        path.insert("path", directory.into());
        dependencies.insert(package, Item::Value(Value::InlineTable(path)));

        Ok(())
    }

    /// Undo [`add_module`](Self::add_module) for one module. The shared dependencies stay.
    pub fn remove_module(&mut self, package: &str, directory: &str) {
        if let Some(dependencies) = self
            .document
            .get_mut("dependencies")
            .and_then(Item::as_table_like_mut)
        {
            dependencies.remove(package);
        }
        if let Some(members) = self
            .document
            .get_mut("workspace")
            .and_then(|workspace| workspace.get_mut("members"))
            .and_then(Item::as_array_mut)
        {
            members.retain(|member| member.as_str() != Some(directory));
            // The first member keeps the space that separated it from the one before.
            if let Some(first) = members.get_mut(0) {
                let single_line = first
                    .decor()
                    .prefix()
                    .and_then(|prefix| prefix.as_str())
                    .is_some_and(|prefix| !prefix.contains('\n'));
                if single_line {
                    first.decor_mut().set_prefix("");
                }
            }
        }
    }

    /// How the application depends on a crate, as a workspace dependency: its own entry, with the
    /// crate's name as the key, and without `optional` or `package`.
    fn shared_dependency(&self, package: &str) -> Result<Item, Error> {
        let dependencies = self
            .document
            .get("dependencies")
            .and_then(Item::as_table_like);
        let found = dependencies.and_then(|table| {
            table.iter().find_map(|(key, item)| {
                let renamed = item
                    .as_table_like()
                    .and_then(|entry| entry.get("package"))
                    .and_then(Item::as_str);
                (renamed == Some(package) || (renamed.is_none() && key == package)).then_some(item)
            })
        });

        let Some(item) = found else {
            return match package {
                "laravel-app-modules" => Ok(Item::Value(Value::from(env!("CARGO_PKG_VERSION")))),
                _ => Err(Error::Scaffold(format!(
                    "The application doesn't depend on `{package}` in Cargo.toml's [dependencies]."
                ))),
            };
        };

        let value = match item {
            Item::Value(Value::InlineTable(entry)) => {
                let mut entry = entry.clone();
                entry.remove("optional");
                entry.remove("package");
                entry.fmt();
                Value::InlineTable(entry)
            }
            Item::Table(entry) => {
                let mut entry = entry.clone().into_inline_table();
                entry.remove("optional");
                entry.remove("package");
                entry.fmt();
                Value::InlineTable(entry)
            }
            Item::Value(value) => {
                let mut value = value.clone();
                value.decor_mut().clear();
                value
            }
            _ => {
                return Err(Error::Scaffold(format!(
                    "The `{package}` dependency in Cargo.toml can't be read."
                )));
            }
        };
        Ok(Item::Value(value))
    }
}

impl std::fmt::Display for Manifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.document.fmt(f)
    }
}

/// The table at `key`, made when it's missing.
fn table<'a>(document: &'a mut DocumentMut, key: &str) -> Result<&'a mut Table, Error> {
    document
        .entry(key)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| Error::Scaffold(format!("`{key}` in Cargo.toml isn't a table")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = r#"[package]
name = "example-app"
version = "0.1.0"
edition = "2024"

[lib]
name = "app"

[dependencies]
laravel-rust = { version = "0.2", features = ["database-sqlite"] }
laravel-app-modules = { path = "../crates/app-modules" }
serde = "1"

[profile.dev]
debug = "line-tables-only"
"#;

    #[test]
    fn a_module_makes_the_application_a_workspace_that_shares_the_framework() {
        let mut manifest = Manifest::parse(APP).unwrap();
        manifest.add_module("blog", "modules/blog").unwrap();
        manifest
            .add_module("blog-post", "modules/blog-post")
            .unwrap();

        let text = manifest.to_string();
        assert!(
            text.contains("blog = { path = \"modules/blog\" }"),
            "{text}"
        );
        assert!(
            text.contains("blog-post = { path = \"modules/blog-post\" }"),
            "{text}"
        );
        assert!(
            text.contains("[workspace]\nmembers = [\"modules/blog\", \"modules/blog-post\"]"),
            "{text}"
        );
        assert!(text.contains("[workspace.dependencies]\nlaravel-rust = { version = \"0.2\", features = [\"database-sqlite\"] }\nlaravel-app-modules = { path = \"../crates/app-modules\" }"), "{text}");
        assert!(
            text.contains("[profile.dev]\ndebug = \"line-tables-only\""),
            "{text}"
        );
        assert!(text.parse::<DocumentMut>().is_ok());
    }

    #[test]
    fn adding_a_module_again_changes_nothing() {
        let mut manifest = Manifest::parse(APP).unwrap();
        manifest.add_module("blog", "modules/blog").unwrap();
        let once = manifest.to_string();
        manifest.add_module("blog", "modules/blog").unwrap();

        assert_eq!(manifest.to_string(), once);
    }

    #[test]
    fn workspace_dependencies_of_the_application_are_kept() {
        let text = APP.replace(
            "[profile.dev]",
            "[workspace]\nmembers = [\"tools/cli\"]\n\n[workspace.dependencies]\nlaravel-rust = \"0.2\"\n\n[profile.dev]",
        );
        let mut manifest = Manifest::parse(&text).unwrap();
        manifest.add_module("blog", "modules/blog").unwrap();

        let text = manifest.to_string();
        assert!(
            text.contains("members = [\"tools/cli\", \"modules/blog\"]"),
            "{text}"
        );
        assert!(
            text.contains(
                "laravel-rust = \"0.2\"\nlaravel-app-modules = { path = \"../crates/app-modules\" }"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_renamed_or_table_dependency_is_shared_under_its_package_name() {
        let text = APP
            .replace(
                "laravel-app-modules = { path = \"../crates/app-modules\" }",
                "modules = { package = \"laravel-app-modules\", version = \"0.1\", optional = true }",
            )
            .replace(
                "laravel-rust = { version = \"0.2\", features = [\"database-sqlite\"] }\n",
                "",
            )
            + "\n[dependencies.laravel-rust]\nversion = \"0.2\"\nfeatures = [\"database-postgres\"]\n";
        let mut manifest = Manifest::parse(&text).unwrap();
        manifest.add_module("blog", "modules/blog").unwrap();

        let text = manifest.to_string();
        assert!(
            text.contains("laravel-app-modules = { version = \"0.1\" }"),
            "{text}"
        );
        assert!(
            text.contains(
                "laravel-rust = { version = \"0.2\", features = [\"database-postgres\"] }"
            ),
            "{text}"
        );
    }

    #[test]
    fn removing_a_module_leaves_the_others() {
        let mut manifest = Manifest::parse(APP).unwrap();
        manifest.add_module("blog", "modules/blog").unwrap();
        manifest.add_module("shop", "modules/shop").unwrap();
        manifest.remove_module("blog", "modules/blog");

        let text = manifest.to_string();
        assert!(!text.contains("blog"), "{text}");
        assert!(text.contains("members = [\"modules/shop\"]"), "{text}");
        assert!(manifest.depends_on_path("shop", "modules/shop"));
        assert!(
            text.contains("shop = { path = \"modules/shop\" }"),
            "{text}"
        );
    }

    #[test]
    fn dependency_names_are_the_names_rust_code_uses() {
        let manifest = Manifest::parse(APP).unwrap();

        assert_eq!(manifest.package_name(), Some("example-app"));
        assert_eq!(
            manifest.dependency_names(),
            ["laravel_rust", "laravel_app_modules", "serde"]
        );
        assert!(!manifest.depends_on_path("serde", "modules/serde"));
    }

    #[test]
    fn a_manifest_without_a_package_is_refused() {
        let error = Manifest::parse("[workspace]\nmembers = []\n")
            .err()
            .unwrap()
            .to_string();

        assert!(error.contains("has no [package]"), "{error}");
    }
}
