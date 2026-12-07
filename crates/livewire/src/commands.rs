//! `make:livewire`: a new component's struct, view and, optionally, test.

use std::fmt::Write as _;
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

    /// The component's view, under `resources/views/livewire`.
    pub(crate) fn view(&self) -> PathBuf {
        let mut path = PathBuf::from("resources/views/livewire");
        for directory in &self.directories {
            path.push(directory.join("-"));
        }
        path.push(format!("{}.html", self.words.join("-")));
        path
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

pub(crate) fn component_stub(names: &Names) -> String {
    let studly = names.studly();
    let view = format!("livewire.{}", names.component());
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

/// Declares `module` in the module file `file`, creating it if needed.
fn declare(file: &Path, module: &str, public: bool) -> std::io::Result<bool> {
    let existing = std::fs::read_to_string(file).unwrap_or_default();
    let declared = existing.lines().any(|line| {
        let line = line.trim();
        line == format!("pub mod {module};") || line == format!("mod {module};")
    });
    if declared {
        return Ok(false);
    }
    let mut contents = existing;
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push('\n');
    }
    let _ = writeln!(
        contents,
        "{}mod {module};",
        if public { "pub " } else { "" }
    );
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

/// Writes a component's files under `base`, and declares its modules.
pub(crate) fn make(
    base: &Path,
    names: &Names,
    force: bool,
    test: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let source = names.source();
    if base.join(&source).exists() && !force || base.join(names.view()).exists() && !force {
        let existing = if base.join(&source).exists() {
            source
        } else {
            names.view()
        };
        console.error(format!(
            "{} already exists. Use --force to replace it.",
            existing.display()
        ));
        return Ok(1);
    }
    write_new(base, &source, &component_stub(names), force, console)?;
    write_new(base, &names.view(), &view_stub(names), force, console)?;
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
/// `resources/views/livewire`.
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
    make(&base, &names, force, test, console)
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
                names.view(),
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
    fn the_component_stub_names_its_view() {
        let names = Names::parse("posts.create-post").unwrap();
        assert!(component_stub(&names).contains("pub struct CreatePost {}"));
        assert!(component_stub(&names).contains("view(\"livewire.posts.create-post\", ())"));
    }
}
