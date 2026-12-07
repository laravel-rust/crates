//! The names a generator derives from the name on the command line.

use heck::{ToSnakeCase, ToTitleCase, ToUpperCamelCase};

use crate::Error;

/// A name such as `Post` or `Blog/Post` (the PHP package's `Blog\Post`): the struct's name and
/// the modules it sits in below a kind's module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Name {
    /// The modules, in snake case, such as `["blog"]`.
    pub(crate) modules: Vec<String>,
    /// The struct's name, in upper camel case, such as `Post`.
    pub(crate) class: String,
}

impl Name {
    /// Reads `text`, a name with `/`, `\` or `::` between its modules.
    pub(crate) fn parse(text: &str, kind: &'static str) -> Result<Self, Error> {
        let invalid = |problem: &str| Error::InvalidName {
            name: text.to_owned(),
            kind,
            problem: problem.to_owned(),
        };
        let normalized = text.trim().replace("::", "/").replace('\\', "/");
        let mut parts: Vec<&str> = normalized.split('/').map(str::trim).collect();
        let class = parts.pop().unwrap_or_default();
        if class.is_empty() || parts.iter().any(|part| part.is_empty()) {
            return Err(invalid("it has an empty part"));
        }
        for part in parts.iter().chain([&class]) {
            if !part
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
            {
                return Err(invalid("use letters, digits and underscores"));
            }
            if part.starts_with(|character: char| character.is_ascii_digit()) {
                return Err(invalid("a part can't start with a digit"));
            }
        }

        let class = class.to_upper_camel_case();
        if is_keyword(&class.to_snake_case()) {
            return Err(invalid("it is a Rust keyword"));
        }
        let modules: Vec<String> = parts.iter().map(|part| part.to_snake_case()).collect();
        if let Some(module) = modules.iter().find(|module| is_keyword(module)) {
            return Err(invalid(&format!("the module `{module}` is a Rust keyword")));
        }

        Ok(Self { modules, class })
    }

    /// The struct's name in snake case, such as `blog_post` for `BlogPost`.
    pub(crate) fn snake(&self) -> String {
        self.class.to_snake_case()
    }

    /// The name in words, in lowercase, such as `blog post`.
    pub(crate) fn words(&self) -> String {
        self.class.to_title_case().to_lowercase()
    }

    /// The plural in words, such as `blog posts`.
    pub(crate) fn plural_words(&self) -> String {
        plural(&self.words())
    }

    /// The model's table by the framework's convention: the snake case name, plural, such as
    /// `blog_posts`.
    pub(crate) fn table(&self) -> String {
        plural(&self.snake())
    }
}

/// The English plural the framework uses for table names: `category` → `categories`,
/// `address` → `addresses`, `post` → `posts`.
pub(crate) fn plural(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    if lower.ends_with('y')
        && !lower.ends_with("ay")
        && !lower.ends_with("ey")
        && !lower.ends_with("oy")
        && !lower.ends_with("uy")
    {
        format!("{}ies", &word[..word.len() - 1])
    } else if ["s", "x", "z", "ch", "sh"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        format!("{word}es")
    } else {
        format!("{word}s")
    }
}

/// Whether `word` is a keyword, which can't name a module or a field.
pub(crate) fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
            | "try"
            | "gen"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_php_and_rust_spellings() {
        let name = Name::parse("Blog\\blog_post", "repository").unwrap();
        assert_eq!(name.modules, ["blog"]);
        assert_eq!(name.class, "BlogPost");
        assert_eq!(name.snake(), "blog_post");
        assert_eq!(name.table(), "blog_posts");
        assert_eq!(name.words(), "blog post");
        assert_eq!(name.plural_words(), "blog posts");
        assert_eq!(
            Name::parse("Admin/Shop::Category", "x").unwrap().modules,
            ["admin", "shop"]
        );
        assert_eq!(Name::parse("Category", "x").unwrap().table(), "categories");
        assert_eq!(Name::parse("Address", "x").unwrap().table(), "addresses");
        assert_eq!(Name::parse("Day", "x").unwrap().table(), "days");
    }

    #[test]
    fn names_that_cant_be_rust_are_refused() {
        for name in [
            "",
            "Blog/",
            "/Post",
            "Po-st",
            "9Lives",
            "../Post",
            "Self",
            "Type",
            "mod/Post",
            "Post Name",
        ] {
            assert!(Name::parse(name, "repository").is_err(), "{name}");
        }
    }
}
