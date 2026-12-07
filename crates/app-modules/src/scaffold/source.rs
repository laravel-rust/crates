//! Small edits to Rust source files: the `modules![..]` list, and `mod` and `use` lines.

use crate::Error;

/// The `src/modules.rs` of an application that lists these crates.
pub(crate) fn list_file(crates: &[&str]) -> String {
    format!(
        "//! The application's modules. `laravel module:make` adds each new module to the list, and\n\
         //! `laravel module:delete` removes it. Each module's priority decides when it registers.\n\
         \n\
         use laravel_app_modules::Modules;\n\
         \n\
         /// The modules compiled into the application. Their statuses decide which ones run.\n\
         pub fn modules() -> Modules {{\n\
         {}\n\
         }}\n",
        list_call(crates, "    ")
    )
}

/// Add a crate to the `modules![..]` list in `source`, unless it's there.
pub(crate) fn add_to_list(source: &str, crate_name: &str) -> Result<String, Error> {
    edit_list(source, |crates| {
        if !crates.iter().any(|existing| existing == crate_name) {
            crates.push(crate_name.to_owned());
        }
    })
}

/// Remove a crate from the `modules![..]` list in `source`.
pub(crate) fn remove_from_list(source: &str, crate_name: &str) -> Result<String, Error> {
    edit_list(source, |crates| {
        crates.retain(|existing| existing != crate_name)
    })
}

fn edit_list(source: &str, edit: impl FnOnce(&mut Vec<String>)) -> Result<String, Error> {
    let not_found = || {
        Error::Scaffold(
            "src/modules.rs has no `laravel_app_modules::modules![..]` list. Add one, as the README shows."
                .to_owned(),
        )
    };
    let start = source.find("modules![").ok_or_else(not_found)?;
    let open = start + "modules![".len();
    let close = open + source[open..].find(']').ok_or_else(not_found)?;

    let mut crates: Vec<String> = source[open..close]
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    edit(&mut crates);

    // The macro's path, such as `laravel_app_modules::modules`, and the indentation of its line.
    let path_start = source[..start]
        .char_indices()
        .rev()
        .find(|(_, character)| {
            !(character.is_alphanumeric() || *character == '_' || *character == ':')
        })
        .map_or(0, |(index, character)| index + character.len_utf8());
    let path = &source[path_start..start + "modules".len()];
    let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
    let indent: String = source[line_start..]
        .chars()
        .take_while(|character| *character == ' ')
        .collect();
    let names: Vec<&str> = crates.iter().map(String::as_str).collect();

    Ok(format!(
        "{}{}{}",
        &source[..path_start],
        call(path, &names, &indent),
        &source[close + 1..]
    ))
}

/// `laravel_app_modules::modules![a, b]`, indented with `indent`.
fn list_call(crates: &[&str], indent: &str) -> String {
    format!(
        "{indent}{}",
        call("laravel_app_modules::modules", crates, indent)
    )
}

/// `path![a, b]`, or one crate per line when the list is long. The first line isn't indented.
fn call(path: &str, crates: &[&str], indent: &str) -> String {
    let single = format!("{path}![{}]", crates.join(", "));
    if indent.len() + single.len() <= 100 {
        return single;
    }

    let lines: String = crates
        .iter()
        .map(|name| format!("{indent}    {name},\n"))
        .collect();
    format!("{path}![\n{lines}{indent}]")
}

/// Make sure `source` declares the module in `declaration`, such as `pub mod models;`. A new
/// declaration goes among the others in name order, as rustfmt orders them, or after the file's
/// doc comment.
pub(crate) fn ensure_mod(source: &str, declaration: &str) -> String {
    let name = module_name(declaration);
    if source
        .lines()
        .any(|line| module_name(line.trim()).is_some() && module_name(line.trim()) == name)
    {
        return source.to_owned();
    }
    insert_sorted(source, declaration, |line| {
        module_name(line).map(ToOwned::to_owned)
    })
}

/// Make sure `source` has the `use` line, such as `pub use post::Post;`, among the others in path
/// order, as rustfmt orders them.
pub(crate) fn ensure_use(source: &str, line: &str) -> String {
    if source.lines().any(|existing| existing.trim() == line) {
        return source.to_owned();
    }
    if source
        .lines()
        .any(|existing| use_path(existing.trim()).is_some())
    {
        return insert_sorted(source, line, |existing| {
            use_path(existing).map(ToOwned::to_owned)
        });
    }
    // Leave a blank line between the `mod` lines and the first `use` line.
    let anchor = source
        .lines()
        .collect::<Vec<_>>()
        .iter()
        .rposition(|existing| module_name(existing.trim()).is_some());
    match anchor {
        Some(index) => {
            let mut lines: Vec<&str> = source.lines().collect();
            let blank = format!("\n{line}");
            lines.insert(index + 1, &blank);
            finish(&lines.join("\n"))
        }
        None => insert_after(source, line, |_| false),
    }
}

/// Insert `new` before the first line whose key is greater than its own, keeping the attributes
/// above that line with it, or after the last line that has a key.
fn insert_sorted(source: &str, new: &str, key: impl Fn(&str) -> Option<String>) -> String {
    let Some(new_key) = key(new) else {
        return insert_after(source, new, |line| key(line).is_some());
    };
    let lines: Vec<&str> = source.lines().collect();
    let keyed: Vec<usize> = (0..lines.len())
        .filter(|index| key(lines[*index].trim()).is_some())
        .collect();
    if keyed.is_empty() {
        return insert_after(source, new, |_| false);
    }

    let before = keyed
        .iter()
        .copied()
        .find(|index| key(lines[*index].trim()).is_some_and(|existing| existing > new_key));
    let mut result: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
    match before {
        Some(mut index) => {
            while index > 0 && lines[index - 1].trim_start().starts_with("#[") {
                index -= 1;
            }
            result.insert(index, new.to_owned());
        }
        None => result.insert(keyed[keyed.len() - 1] + 1, new.to_owned()),
    }
    finish(&result.join("\n"))
}

/// Insert `new` after the last line that `matches`, or after the leading doc comment with blank
/// lines around it.
fn insert_after(source: &str, new: &str, matches: impl Fn(&str) -> bool) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut result: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();

    match lines.iter().rposition(|line| matches(line.trim())) {
        Some(index) => result.insert(index + 1, new.to_owned()),
        None => {
            let docs = lines
                .iter()
                .take_while(|line| line.trim_start().starts_with("//!"))
                .count();
            let mut end = docs;
            while lines.get(end).is_some_and(|line| line.trim().is_empty()) {
                end += 1;
            }

            let mut inserted = Vec::new();
            if docs > 0 {
                inserted.push(String::new());
            }
            inserted.push(new.to_owned());
            if end < lines.len() {
                inserted.push(String::new());
            }
            result.splice(docs..end, inserted);
        }
    }
    finish(&result.join("\n"))
}

fn finish(text: &str) -> String {
    let mut text = text.trim_end().to_owned();
    text.push('\n');
    text
}

/// The module a line like `pub mod models;` declares.
fn module_name(line: &str) -> Option<&str> {
    let rest = line
        .strip_prefix("pub mod ")
        .or_else(|| line.strip_prefix("pub(crate) mod "))
        .or_else(|| line.strip_prefix("mod "))?;
    rest.strip_suffix(';').map(str::trim)
}

/// The path a line like `pub use post::Post;` imports.
fn use_path(line: &str) -> Option<&str> {
    line.strip_prefix("use ")
        .or_else(|| line.strip_prefix("pub use "))
        .or_else(|| line.strip_prefix("pub(crate) use "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_list_file_lists_the_crates() {
        let file = list_file(&["blog"]);

        assert!(
            file.contains(
                "pub fn modules() -> Modules {\n    laravel_app_modules::modules![blog]\n}\n"
            ),
            "{file}"
        );
        assert!(list_file(&[]).contains("laravel_app_modules::modules![]"));
    }

    #[test]
    fn crates_are_added_once_and_removed() {
        let file = list_file(&["blog"]);
        let added = add_to_list(&file, "shop").unwrap();
        assert!(
            added.contains("    laravel_app_modules::modules![blog, shop]\n"),
            "{added}"
        );
        assert_eq!(add_to_list(&added, "shop").unwrap(), added);

        let removed = remove_from_list(&added, "blog").unwrap();
        assert!(
            removed.contains("    laravel_app_modules::modules![shop]\n"),
            "{removed}"
        );
    }

    #[test]
    fn what_follows_the_list_is_kept() {
        let source = "pub fn modules() -> Modules {\n    laravel_app_modules::modules![blog]\n        .activator(Custom)\n}\n";
        let added = add_to_list(source, "shop").unwrap();

        assert_eq!(
            added,
            "pub fn modules() -> Modules {\n    laravel_app_modules::modules![blog, shop]\n        .activator(Custom)\n}\n"
        );
    }

    #[test]
    fn a_long_list_has_a_crate_per_line() {
        let crates: Vec<String> = (0..12)
            .map(|index| format!("module_number_{index}"))
            .collect();
        let names: Vec<&str> = crates.iter().map(String::as_str).collect();
        let file = list_file(&names);

        assert!(
            file.contains("    laravel_app_modules::modules![\n        module_number_0,\n"),
            "{file}"
        );
        let removed = remove_from_list(&file, "module_number_0").unwrap();
        assert!(!removed.contains("module_number_0,"), "{removed}");
        assert!(removed.contains("module_number_11"), "{removed}");
    }

    #[test]
    fn a_missing_list_is_an_error() {
        assert!(add_to_list("pub fn modules() {}", "blog").is_err());
    }

    #[test]
    fn mod_lines_go_after_the_last_one() {
        let source =
            "//! The module.\n\npub mod http;\npub mod routes;\n\nuse laravel::prelude::*;\n";
        let added = ensure_mod(source, "pub mod models;");

        assert_eq!(
            added,
            "//! The module.\n\npub mod http;\npub mod models;\npub mod routes;\n\nuse laravel::prelude::*;\n"
        );
        assert_eq!(ensure_mod(&added, "pub mod models;"), added);
        assert_eq!(ensure_mod(&added, "mod models;"), added);
    }

    #[test]
    fn mod_lines_keep_the_order_rustfmt_gives_them() {
        let mut source = "//! The module.\n\npub mod config;\npub mod http;\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\n".to_owned();
        for declaration in [
            "pub mod rules;",
            "mod console;",
            "pub mod a_b;",
            "pub mod ab;",
            "pub mod zebra;",
        ] {
            source = ensure_mod(&source, declaration);
        }

        assert_eq!(
            source,
            "//! The module.\n\npub mod a_b;\npub mod ab;\npub mod config;\nmod console;\npub mod http;\npub mod rules;\n#[path = \"../database/seeders/mod.rs\"]\npub mod seeders;\npub mod zebra;\n"
        );
    }

    #[test]
    fn the_first_mod_line_goes_after_the_doc_comment() {
        assert_eq!(
            ensure_mod("//! Models.\n", "mod post;"),
            "//! Models.\n\nmod post;\n"
        );
        assert_eq!(ensure_mod("", "mod post;"), "mod post;\n");
    }

    #[test]
    fn use_lines_go_after_the_last_use_or_below_the_mod_lines() {
        let source = "//! Models.\n\nmod post;\n";
        let first = ensure_use(source, "pub use post::Post;");
        assert_eq!(first, "//! Models.\n\nmod post;\n\npub use post::Post;\n");

        let second = ensure_use(&ensure_mod(&first, "mod tag;"), "pub use tag::Tag;");
        assert_eq!(
            second,
            "//! Models.\n\nmod post;\nmod tag;\n\npub use post::Post;\npub use tag::Tag;\n"
        );
        assert_eq!(ensure_use(&second, "pub use tag::Tag;"), second);

        let third = ensure_use(
            &ensure_mod(&second, "mod comment;"),
            "pub use comment::Comment;",
        );
        assert_eq!(
            third,
            "//! Models.\n\nmod comment;\nmod post;\nmod tag;\n\npub use comment::Comment;\npub use post::Post;\npub use tag::Tag;\n"
        );

        let seeders = ensure_use(
            "//! Seeders.\n\nmod demo;\n\nuse laravel::db::seeder;\n",
            "pub use demo::shop_demo;",
        );
        assert_eq!(
            seeders,
            "//! Seeders.\n\nmod demo;\n\npub use demo::shop_demo;\nuse laravel::db::seeder;\n"
        );
    }
}
