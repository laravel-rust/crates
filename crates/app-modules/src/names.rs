//! A module's name in each of the forms the crate uses.

use laravel::str::Str;

use crate::Error;

/// Names a module crate can't have: Rust's keywords, the crates every Rust program can see, the
/// application's own library, the framework, and names Cargo or Windows reserve.
const RESERVED: &[&str] = &[
    "abstract",
    "alloc",
    "app",
    "as",
    "async",
    "await",
    "aux",
    "become",
    "box",
    "break",
    "build",
    "com1",
    "com2",
    "com3",
    "com4",
    "con",
    "const",
    "continue",
    "core",
    "crate",
    "deps",
    "do",
    "dyn",
    "else",
    "enum",
    "examples",
    "extern",
    "false",
    "final",
    "fn",
    "for",
    "gen",
    "if",
    "impl",
    "in",
    "incremental",
    "laravel",
    "let",
    "loop",
    "lpt1",
    "lpt2",
    "lpt3",
    "macro",
    "match",
    "mod",
    "move",
    "mut",
    "nul",
    "override",
    "prn",
    "priv",
    "proc_macro",
    "pub",
    "ref",
    "return",
    "self",
    "static",
    "std",
    "struct",
    "super",
    "test",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "unsafe",
    "unsized",
    "use",
    "virtual",
    "where",
    "while",
    "yield",
];

/// The forms of a module's name.
///
/// `Blog Post`, `blog-post`, `blog_post` and `BlogPost` all name the module `BlogPost`, whose
/// crate is `blog_post` in the package `blog-post`, in the directory `modules/blog-post`, with the
/// alias `blogpost`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModuleNames {
    /// `BlogPost`: the module's name.
    pub studly: String,
    /// `blog_post`: the crate's name, used in Rust code.
    pub snake: String,
    /// `blog-post`: the package's name and its directory.
    pub kebab: String,
    /// `blogpost`: the alias, which namespaces views, translations and assets.
    pub lower: String,
}

impl ModuleNames {
    /// The names of a new module, or why the name can't be a module's.
    pub fn new(input: &str) -> Result<Self, Error> {
        let studly = studly(input);
        let valid = studly
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && studly
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return Err(Error::InvalidName(format!(
                "The module name [{input}] is invalid. A module name starts with a letter and has only letters, digits, hyphens and underscores."
            )));
        }

        let names = Self::of(&studly);
        if RESERVED.contains(&names.snake.as_str()) {
            return Err(Error::InvalidName(format!(
                "The module name [{input}] is reserved: its crate would be named `{}`. Choose another name.",
                names.snake
            )));
        }

        Ok(names)
    }

    /// The names of a module named `studly`, without checking it.
    pub fn of(studly: &str) -> Self {
        Self {
            studly: studly.to_owned(),
            snake: studly.snake(),
            kebab: studly.kebab(),
            lower: studly.to_lowercase(),
        }
    }
}

/// `blog-post`, `blog_post`, `blog post` and `blogPost` become `BlogPost`.
pub(crate) fn studly(name: &str) -> String {
    name.trim().studly()
}

/// Whether `given` names the module named `name` whose crate is `crate_name`: the same name in
/// any case, the same name in studly case, or the crate's name.
pub(crate) fn matches(given: &str, name: &str, crate_name: Option<&str>) -> bool {
    let given = given.trim();
    given.eq_ignore_ascii_case(name)
        || studly(given).eq_ignore_ascii_case(name)
        || crate_name.is_some_and(|crate_name| given == crate_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_of_a_name_becomes_the_same_module() {
        for input in [
            "BlogPost",
            "blog-post",
            "blog_post",
            "blog post",
            "blogPost",
        ] {
            let names = ModuleNames::new(input).unwrap();

            assert_eq!(names.studly, "BlogPost");
            assert_eq!(names.snake, "blog_post");
            assert_eq!(names.kebab, "blog-post");
            assert_eq!(names.lower, "blogpost");
        }
    }

    #[test]
    fn a_one_word_name_has_one_form_in_lower_case() {
        let names = ModuleNames::new("blog").unwrap();

        assert_eq!(names.studly, "Blog");
        assert_eq!(names.snake, "blog");
        assert_eq!(names.kebab, "blog");
        assert_eq!(names.lower, "blog");
    }

    #[test]
    fn names_that_cant_be_a_crate_are_refused() {
        for input in ["", "1blog", "blog!", "bl/og", "../blog", "blog.post", "é"] {
            let error = ModuleNames::new(input).unwrap_err().to_string();
            assert!(error.contains("is invalid"), "{input}: {error}");
        }
    }

    #[test]
    fn reserved_names_are_refused() {
        for input in ["App", "laravel", "Std", "test", "Self", "match", "Core"] {
            let error = ModuleNames::new(input).unwrap_err().to_string();
            assert!(error.contains("is reserved"), "{input}: {error}");
        }
    }

    #[test]
    fn names_match_in_any_case_and_form() {
        assert!(matches("blog", "Blog", None));
        assert!(matches("BLOG", "Blog", None));
        assert!(matches("blog-post", "BlogPost", None));
        assert!(matches("blog_post", "BlogPost", Some("blog_post")));
        assert!(!matches("shop", "Blog", Some("blog")));
    }
}
