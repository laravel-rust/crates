//! `make:livewire`: a new component's struct, view and, optionally, test.

use std::path::{Path, PathBuf};

use laravel::console::{Console, command};

/// A component's name in each of the forms its files need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Names {
    /// The directories, as words: `["posts"]`.
    directories: Vec<Vec<String>>,
    /// The component's own words: `["create", "post"]`.
    words: Vec<String>,
}

impl Names {
    /// Reads `posts.create-post`, `Posts/CreatePost`, `create_post` and the like.
    pub(crate) fn parse(name: &str) -> Result<Self, String> {
        let segments: Vec<&str> = name.split(['.', '/', '\\']).collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            return Err(format!(
                "`{name}` isn't a component name, such as `counter` or `posts.create-post`"
            ));
        }
        let mut words = Vec::new();
        for segment in &segments {
            if !segment.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '-' || character == '_'
            }) {
                return Err(format!(
                    "`{segment}` has characters a component name can't have"
                ));
            }
            let split = split_words(segment);
            if split.is_empty()
                || split[0].starts_with(|character: char| character.is_ascii_digit())
            {
                return Err(format!("`{segment}` must start with a letter"));
            }
            words.push(split);
        }
        let own = words.pop().unwrap_or_default();
        for module in words.iter().chain(std::iter::once(&own)) {
            let snake = module.join("_");
            if RESERVED.contains(&snake.as_str()) {
                return Err(format!(
                    "`{snake}` is a Rust keyword, so it can't name a module"
                ));
            }
        }
        Ok(Self {
            directories: words,
            words: own,
        })
    }

    /// The component's name: `posts.create-post`.
    pub(crate) fn component(&self) -> String {
        self.directories
            .iter()
            .chain(std::iter::once(&self.words))
            .map(|words| words.join("-"))
            .collect::<Vec<_>>()
            .join(".")
    }

    /// The struct's name: `CreatePost`.
    pub(crate) fn studly(&self) -> String {
        self.words
            .iter()
            .map(|word| {
                let mut characters = word.chars();
                characters.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(characters).collect()
                })
            })
            .collect()
    }

    /// The module of the component's file: `create_post`.
    fn module(&self) -> String {
        self.words.join("_")
    }

    /// The directories' modules: `["posts"]`.
    fn directory_modules(&self) -> Vec<String> {
        self.directories
            .iter()
            .map(|words| words.join("_"))
            .collect()
    }

    /// The component's source file, under `src/livewire`.
    pub(crate) fn source(&self) -> PathBuf {
        let mut path = PathBuf::from("src/livewire");
        for module in self.directory_modules() {
            path.push(module);
        }
        path.push(format!("{}.rs", self.module()));
        path
    }

    /// The component's view, under `resources/views` and the directories of `prefix`, which is
    /// `LIVEWIRE_VIEW_PREFIX`: `resources/views/livewire` unless the application changed it.
    pub(crate) fn view(&self, prefix: &str) -> PathBuf {
        let mut path = PathBuf::from("resources/views");
        for directory in view_directories(prefix) {
            path.push(directory);
        }
        for directory in &self.directories {
            path.push(directory.join("-"));
        }
        path.push(format!("{}.html", self.words.join("-")));
        path
    }

    /// The name of the component's view, as a component without a `render` method finds it:
    /// `livewire.posts.create-post`.
    fn view_name(&self, prefix: &str) -> String {
        view_directories(prefix)
            .map(str::to_owned)
            .chain(std::iter::once(self.component()))
            .collect::<Vec<_>>()
            .join(".")
    }

    /// The component's test.
    pub(crate) fn test(&self) -> PathBuf {
        let mut name = String::from("livewire");
        for module in self.directory_modules() {
            name.push('_');
            name.push_str(&module);
        }
        name.push('_');
        name.push_str(&self.module());
        PathBuf::from("tests").join(format!("{name}.rs"))
    }

    /// The component's module path from the crate root: `livewire::posts::create_post`.
    pub(crate) fn module_path(&self) -> String {
        let mut path = String::from("livewire");
        for module in self.directory_modules() {
            path.push_str("::");
            path.push_str(&module);
        }
        path.push_str("::");
        path.push_str(&self.module());
        path
    }
}

/// The directories a view prefix names: `admin.live` is `admin` and `live`, and so is
/// `admin/live`. A component without a `render` method reads the prefix the same way.
pub(crate) fn view_directories(prefix: &str) -> impl Iterator<Item = &str> {
    prefix.split(['.', '/']).filter(|part| !part.is_empty())
}

/// Checks that views under `prefix` are files of the application, which the command can write.
fn check_view_prefix(prefix: &str) -> Result<(), String> {
    if prefix.contains("::") {
        return Err(format!(
            "`LIVEWIRE_VIEW_PREFIX` is `{prefix}`, a view namespace: `make:livewire` writes views under `resources/views`, so it can't make this component's view"
        ));
    }
    let plain = view_directories(prefix).all(|part| {
        part.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
    });
    if plain {
        Ok(())
    } else {
        Err(format!(
            "`LIVEWIRE_VIEW_PREFIX` is `{prefix}`, which isn't a view directory such as `livewire` or `components.livewire`"
        ))
    }
}

const RESERVED: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
    "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe",
    "use", "where", "while", "abstract", "become", "box", "do", "final", "macro", "override",
    "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// `CreatePost`, `create_post` and `create-post` are each the words `create` and `post`.
fn split_words(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for character in segment.chars() {
        if character == '-' || character == '_' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if character.is_ascii_uppercase() && previous_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        previous_lower = character.is_ascii_lowercase() || character.is_ascii_digit();
        current.push(character.to_ascii_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

pub(crate) fn component_stub(names: &Names, prefix: &str) -> String {
    let studly = names.studly();
    let view = names.view_name(prefix);
    format!(
        "use laravel::view::{{View, view}};\n\
         use laravel_livewire::prelude::*;\n\
         \n\
         #[derive(Default, Component)]\n\
         pub struct {studly} {{}}\n\
         \n\
         #[component]\n\
         impl {studly} {{\n    \
             fn render(&self) -> View {{\n        \
                 view(\"{view}\", ())\n    \
             }}\n\
         }}\n"
    )
}

pub(crate) fn view_stub(names: &Names) -> String {
    format!(
        "<div>\n    {{# The {} component. A component's view has one root element. #}}\n</div>\n",
        names.component()
    )
}

pub(crate) fn test_stub(names: &Names) -> String {
    let studly = names.studly();
    let module = names.module_path();
    format!(
        "use laravel::testing::prelude::*;\n\
         use laravel_livewire::Livewire;\n\
         \n\
         use app::{module}::{studly};\n\
         \n\
         #[laravel::test]\n\
         async fn the_component_renders(app: Application) {{\n    \
             Livewire::test::<{studly}>(&app).await.assert_ok();\n\
         }}\n"
    )
}

/// The module a line declares, as `mod posts;`, `pub mod posts;` and `pub(crate) mod posts;` do.
fn declared_module(line: &str) -> Option<&str> {
    let line = line.trim();
    let rest = match line.strip_prefix("pub") {
        Some(rest) if rest.starts_with('(') => rest.split_once(')')?.1.trim_start(),
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => line,
    };
    let name = rest.strip_prefix("mod ")?.strip_suffix(';')?.trim();
    let named = !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    named.then_some(name)
}

/// `existing` with `module` declared, or `None` when it declares the module already. The new
/// line goes among the file's first run of `mod` lines, before the first module with a greater
/// name, where rustfmt would move it; a file without `mod` lines gets it at its end.
fn with_declaration(existing: &str, module: &str, public: bool) -> Option<String> {
    let lines: Vec<&str> = existing.lines().collect();
    if lines
        .iter()
        .any(|line| declared_module(line) == Some(module))
    {
        return None;
    }
    let declaration = format!("{}mod {module};", if public { "pub " } else { "" });

    // An attribute or a comment above a `mod` line belongs to it, and stays with it.
    let attached = |line: &str| {
        let line = line.trim_start();
        line.starts_with("#[") || (line.starts_with("//") && !line.starts_with("//!"))
    };
    let position = lines
        .iter()
        .position(|line| declared_module(line).is_some())
        .map(|first| {
            let mut end = first + 1;
            let mut before = None;
            let mut index = first;
            while index < lines.len() {
                let line = lines[index];
                if let Some(name) = declared_module(line) {
                    if before.is_none() && name > module {
                        before = Some(index);
                    }
                    end = index + 1;
                } else if !attached(line) {
                    break;
                }
                index += 1;
            }
            before.map_or(end, |mut index| {
                while index > 0 && attached(lines[index - 1]) {
                    index -= 1;
                }
                index
            })
        });

    let mut result: Vec<&str> = lines;
    match position {
        Some(position) => result.insert(position, &declaration),
        None => result.push(&declaration),
    }
    let newline = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut contents = result.join(newline);
    contents.push_str(newline);
    Some(contents)
}

/// Declares `module` in the module file `file`, creating it if needed.
fn declare(file: &Path, module: &str, public: bool) -> std::io::Result<bool> {
    let existing = std::fs::read_to_string(file).unwrap_or_default();
    let Some(contents) = with_declaration(&existing, module, public) else {
        return Ok(false);
    };
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(file, contents)?;
    Ok(true)
}

fn write_new(
    base: &Path,
    path: &Path,
    contents: &str,
    force: bool,
    console: &mut Console,
) -> laravel::Result<bool> {
    let full = base.join(path);
    if full.exists() && !force {
        console.error(format!(
            "{} already exists. Use --force to replace it.",
            path.display()
        ));
        return Ok(false);
    }
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&full, contents)?;
    console.info(format!("Created {}", path.display()));
    Ok(true)
}

/// Writes a component's files under `base`, with its view where `prefix`, the application's
/// `LIVEWIRE_VIEW_PREFIX`, puts components' views, and declares its modules.
pub(crate) fn make(
    base: &Path,
    names: &Names,
    prefix: &str,
    force: bool,
    test: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if let Err(message) = check_view_prefix(prefix) {
        console.error(message);
        return Ok(1);
    }
    let source = names.source();
    let view = names.view(prefix);
    if base.join(&source).exists() && !force || base.join(&view).exists() && !force {
        let existing = if base.join(&source).exists() {
            source
        } else {
            view
        };
        console.error(format!(
            "{} already exists. Use --force to replace it.",
            existing.display()
        ));
        return Ok(1);
    }
    write_new(
        base,
        &source,
        &component_stub(names, prefix),
        force,
        console,
    )?;
    write_new(base, &view, &view_stub(names), force, console)?;
    if test {
        write_new(base, &names.test(), &test_stub(names), force, console)?;
    }

    // Declare `livewire` in the crate root, then each directory in its parent, then the file...
    let root = ["src/lib.rs", "src/main.rs"]
        .iter()
        .map(|file| base.join(file))
        .find(|file| file.exists())
        .unwrap_or_else(|| base.join("src/lib.rs"));
    if declare(&root, "livewire", true)? {
        console.info(format!(
            "Declared `livewire` in {}",
            root.strip_prefix(base).unwrap_or(&root).display()
        ));
    }
    let mut directory = base.join("src/livewire");
    for module in names.directory_modules() {
        declare(&directory.join("mod.rs"), &module, true)?;
        directory.push(module);
    }
    declare(&directory.join("mod.rs"), &names.module(), true)?;
    console.success(format!(
        "The `{}` component is ready: render it with {{{{ livewire(\"{}\") }}}}.",
        names.studly(),
        names.component()
    ));
    Ok(0)
}

/// Create a Livewire component: its struct in `src/livewire` and its view in
/// `resources/views/livewire`, or where `LIVEWIRE_VIEW_PREFIX` puts components' views.
#[command("make:livewire")]
pub async fn make_livewire(
    /// The component's name, such as `counter`, `posts.create-post` or `Posts/CreatePost`.
    name: String,
    /// Replace the component's files when they exist.
    #[arg(long)]
    force: bool,
    /// Also write a test for the component in `tests`.
    #[arg(long)]
    test: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let names = match Names::parse(&name) {
        Ok(names) => names,
        Err(message) => {
            console.error(message);
            return Ok(1);
        }
    };
    let base = laravel::config().app.base_path.clone();
    let prefix = crate::config::LivewireConfig::current().view_prefix;
    make(&base, &names, &prefix, force, test, console)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_in_every_form() {
        for name in [
            "posts.create-post",
            "Posts/CreatePost",
            "posts.create_post",
            "Posts\\createPost",
        ] {
            let names = Names::parse(name).unwrap();
            assert_eq!(names.component(), "posts.create-post", "{name}");
            assert_eq!(names.studly(), "CreatePost", "{name}");
            assert_eq!(
                names.source(),
                PathBuf::from("src/livewire/posts/create_post.rs")
            );
            assert_eq!(
                names.view("livewire"),
                PathBuf::from("resources/views/livewire/posts/create-post.html")
            );
            assert_eq!(
                names.test(),
                PathBuf::from("tests/livewire_posts_create_post.rs")
            );
        }
        let counter = Names::parse("counter").unwrap();
        assert_eq!(counter.component(), "counter");
        assert_eq!(counter.studly(), "Counter");
        assert_eq!(counter.module_path(), "livewire::counter");
    }

    #[test]
    fn names_that_cant_be_modules_are_refused() {
        for name in [
            "",
            "posts.",
            "../etc/passwd",
            "type",
            "posts.match",
            "2fast",
            "a b",
            "posts..x",
        ] {
            assert!(Names::parse(name).is_err(), "{name:?} was accepted");
        }
    }

    #[test]
    fn modules_are_declared_where_rustfmt_keeps_them() {
        // A new application's `src/lib.rs`: `livewire` goes between `listeners` and `models`.
        let root = "mod app;\npub mod config;\npub mod listeners;\npub mod models;\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\npub mod testing;\n\npub use app::{configure, create};\n";
        assert_eq!(
            with_declaration(root, "livewire", true).unwrap(),
            "mod app;\npub mod config;\npub mod listeners;\npub mod livewire;\npub mod models;\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\npub mod testing;\n\npub use app::{configure, create};\n"
        );
        // An attribute stays with the line it is on...
        assert_eq!(
            with_declaration(root, "routes", true).unwrap(),
            "mod app;\npub mod config;\npub mod listeners;\npub mod models;\npub mod routes;\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\npub mod testing;\n\npub use app::{configure, create};\n"
        );
        // ...and the last module of the run goes after it, not at the end of the file.
        assert_eq!(
            with_declaration(root, "widgets", false).unwrap(),
            "mod app;\npub mod config;\npub mod listeners;\npub mod models;\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\npub mod testing;\nmod widgets;\n\npub use app::{configure, create};\n"
        );

        // `src/livewire/mod.rs`, one component after another, in rustfmt's order: by name, as text.
        let mut modules = String::new();
        for module in [
            "posts", "counter", "step_2", "step10", "step2", "zebra", "a",
        ] {
            modules = with_declaration(&modules, module, true).unwrap();
        }
        assert_eq!(
            modules,
            "pub mod a;\npub mod counter;\npub mod posts;\npub mod step10;\npub mod step2;\npub mod step_2;\npub mod zebra;\n"
        );
    }

    #[test]
    fn a_module_is_declared_once_however_it_is_written() {
        for existing in [
            "pub mod livewire;\n",
            "mod livewire;\n",
            "pub(crate) mod livewire;\n",
            "    pub mod livewire;\n",
        ] {
            assert_eq!(
                with_declaration(existing, "livewire", true),
                None,
                "{existing:?}"
            );
        }
        // Other lines that only look like it don't count, and the line goes at the end of a
        // file without `mod` lines.
        let other =
            "//! The crate.\n\nuse livewire::Thing;\n// mod livewire;\npublic mod livewire;\n";
        assert_eq!(
            with_declaration(other, "livewire", true).unwrap(),
            format!("{other}pub mod livewire;\n")
        );
        assert_eq!(
            with_declaration("", "livewire", true).unwrap(),
            "pub mod livewire;\n"
        );
        // An attribute on the file's first module isn't taken from it, and a file keeps its
        // line endings.
        assert_eq!(
            with_declaration("#[cfg(test)]\nmod testing;\n", "livewire", true).unwrap(),
            "pub mod livewire;\n#[cfg(test)]\nmod testing;\n"
        );
        assert_eq!(
            with_declaration("pub mod http;\r\npub mod models;\r\n", "livewire", true).unwrap(),
            "pub mod http;\r\npub mod livewire;\r\npub mod models;\r\n"
        );
        assert_eq!(
            with_declaration("pub mod models;", "livewire", true).unwrap(),
            "pub mod livewire;\npub mod models;\n"
        );
    }

    #[test]
    fn the_component_stub_names_its_view() {
        let names = Names::parse("posts.create-post").unwrap();
        let stub = component_stub(&names, "livewire");
        assert!(stub.contains("pub struct CreatePost {}"));
        assert!(stub.contains("view(\"livewire.posts.create-post\", ())"));
    }

    #[test]
    fn the_view_follows_the_view_prefix() {
        let names = Names::parse("posts.create-post").unwrap();
        for (prefix, file, view) in [
            (
                "components",
                "resources/views/components/posts/create-post.html",
                "components.posts.create-post",
            ),
            (
                "admin.live",
                "resources/views/admin/live/posts/create-post.html",
                "admin.live.posts.create-post",
            ),
            (
                "",
                "resources/views/posts/create-post.html",
                "posts.create-post",
            ),
        ] {
            assert!(check_view_prefix(prefix).is_ok(), "{prefix}");
            assert_eq!(names.view(prefix), PathBuf::from(file), "{prefix}");
            assert!(
                component_stub(&names, prefix).contains(&format!("view(\"{view}\", ())")),
                "{prefix}"
            );
        }
        // A prefix that names no directory of the application's views makes no file.
        for prefix in ["admin::livewire", "live wire", "a\\b", "x.<y>"] {
            assert!(check_view_prefix(prefix).is_err(), "{prefix}");
        }
        // A component without a `render` method renders the view the stub names, whichever way
        // the prefix parts its directories...
        for (prefix, view) in [
            ("livewire", "livewire.posts.create-post"),
            (
                "components/livewire",
                "components.livewire.posts.create-post",
            ),
            (
                "/components//livewire/",
                "components.livewire.posts.create-post",
            ),
            (".admin.live.", "admin.live.posts.create-post"),
            ("", "posts.create-post"),
        ] {
            let config = crate::config::LivewireConfig {
                view_prefix: prefix.to_owned(),
                ..Default::default()
            };
            assert_eq!(
                crate::lifecycle::default_view(&config, "posts.create-post"),
                view,
                "{prefix}"
            );
            assert!(
                component_stub(&names, prefix).contains(&format!("view(\"{view}\", ())")),
                "{prefix}"
            );
        }
        // Dots and slashes only part directories, so none leads out of the views.
        assert_eq!(
            names.view("../../etc"),
            PathBuf::from("resources/views/etc/posts/create-post.html")
        );
    }
}
