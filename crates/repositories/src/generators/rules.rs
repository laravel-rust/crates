//! The `--rules` option: the PHP package's `field=>rule|rule:argument` syntax, turned into the
//! framework's `Rules`.

use crate::Error;

/// The rules of one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldRules {
    pub(crate) field: String,
    pub(crate) rules: Vec<String>,
}

/// Reads `--rules`, such as `title=>required|min:2, status=>in:draft,published`.
///
/// A comma starts a new field only when a `field=>` follows it, so a rule's own commas, as in
/// `in:draft,published`, stay in the rule. (The PHP package splits at every comma.)
pub(crate) fn parse(rules: &str) -> Result<Vec<FieldRules>, Error> {
    let invalid = |problem: String| Error::InvalidName {
        name: rules.to_owned(),
        kind: "--rules list",
        problem,
    };
    let mut fields: Vec<FieldRules> = Vec::new();
    let mut rest = rules.trim();
    while !rest.is_empty() {
        let Some((field, after)) = rest.split_once("=>") else {
            return Err(invalid(format!("`{rest}` doesn't name a field with `=>`")));
        };
        let field = field.trim().trim_start_matches(',').trim().to_owned();
        if field.is_empty()
            || !field.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '_' || character == '.'
            })
        {
            return Err(invalid(format!("`{field}` isn't a field name")));
        }
        // This field's rules run up to the comma before the next `field=>`...
        let end = next_field(after).unwrap_or(after.len());
        let list = after[..end].trim().trim_end_matches(',').trim();
        let parsed: Vec<String> = list
            .split('|')
            .map(str::trim)
            .filter(|rule| !rule.is_empty())
            .map(str::to_owned)
            .collect();
        match fields.iter_mut().find(|existing| existing.field == field) {
            Some(existing) => existing.rules.extend(parsed),
            None => fields.push(FieldRules {
                field,
                rules: parsed,
            }),
        }
        rest = after[end..].trim();
    }
    Ok(fields)
}

/// The position of the comma that starts the next `field=>`, if any.
fn next_field(text: &str) -> Option<usize> {
    let mut search = 0;
    while let Some(arrow) = text[search..].find("=>") {
        let arrow = search + arrow;
        let comma = text[..arrow].rfind(',')?;
        let name = text[comma + 1..arrow].trim();
        if !name.is_empty()
            && name.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '_' || character == '.'
            })
        {
            return Some(comma);
        }
        search = arrow + 2;
    }
    None
}

/// What one field's PHP rules become in Rust.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Translated {
    /// The `Rule` expressions, in order, for a create.
    pub(crate) create: Vec<String>,
    /// The same for an update, where `unique` ignores the updated row.
    pub(crate) update: Vec<String>,
    /// Whether the list holds a database rule builder, so it's written as a tuple.
    pub(crate) tuple: bool,
    /// Whether the field is `nullable`.
    pub(crate) nullable: bool,
    /// Whether the field is `sometimes`.
    pub(crate) sometimes: bool,
    /// The rules that have no counterpart, which the generated code names in a comment.
    pub(crate) unknown: Vec<String>,
    /// Whether the rules use `DatabaseRules`.
    pub(crate) database: bool,
}

/// What PHP's size rules (`min`, `max`, `between` and `size`) measure. Laravel decides by the
/// value and the field's other rules; here the other rules decide, in the same order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Size {
    /// A string's length, the default.
    Length,
    /// A number, with `integer`, `numeric` or `decimal`.
    Value,
    /// A list's items, with `array` or `list`.
    Items,
    /// A file's kilobytes, with `file`, `image`, `mimes`, `mimetypes` or `extensions`.
    Kilobytes,
}

impl Size {
    fn of(rules: &[String]) -> Self {
        let mut size = Self::Length;
        for rule in rules {
            let name = rule
                .split(':')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            match name.as_str() {
                "integer" | "numeric" | "decimal" => return Self::Value,
                "array" | "list" => size = Self::Items,
                "file" | "image" | "mimes" | "mimetypes" | "extensions" if size == Self::Length => {
                    size = Self::Kilobytes;
                }
                _ => {}
            }
        }
        size
    }

    /// The constructors of a lower and an upper bound.
    fn bounds(self) -> (&'static str, &'static str) {
        match self {
            Self::Length => ("min_length", "max_length"),
            Self::Value => ("min_value", "max_value"),
            Self::Items => ("min_items", "max_items"),
            Self::Kilobytes => ("min_kilobytes", "max_kilobytes"),
        }
    }

    /// `value` as an argument of a bound: any number for a value, a count otherwise.
    fn argument(self, value: &str) -> Option<String> {
        let value = value.trim();
        match self {
            Self::Value => value
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .map(|_| value.to_owned()),
            _ => value.parse::<usize>().ok().map(|count| count.to_string()),
        }
    }
}

/// Turns `rules` of `field` into Rust, for the model `model` with the table `table`.
///
/// `integer`, `numeric`, `boolean` and `array` add nothing: the input's field types check them,
/// and they only decide what `min`, `max`, `between` and `size` measure.
pub(crate) fn translate(field: &str, rules: &[String], model: &str, table: &str) -> Translated {
    let mut translated = Translated::default();
    let size = Size::of(rules);
    let (lower, upper) = size.bounds();
    for rule in rules {
        let (name, arguments) = match rule.split_once(':') {
            Some((name, arguments)) => (name.trim().to_ascii_lowercase(), Some(arguments.trim())),
            None => (rule.trim().to_ascii_lowercase(), None),
        };
        let list = |arguments: &str| -> String {
            let items: Vec<String> = arguments
                .split(',')
                .map(|item| format!("{:?}", item.trim()))
                .collect();
            format!("[{}]", items.join(", "))
        };
        let count = |text: &str| {
            text.trim()
                .parse::<usize>()
                .ok()
                .map(|value| value.to_string())
        };
        let two =
            |text: &str, parse: &dyn Fn(&str) -> Option<String>| -> Option<(String, String)> {
                let (low, high) = text.split_once(',')?;
                Some((parse(low)?, parse(high)?))
            };
        let bound = |constructor: &str, value: &str| -> Option<String> {
            size.argument(value)
                .map(|value| format!("Rule::{constructor}({value})"))
        };

        let simple = |constructor: &str| vec![format!("Rule::{constructor}()")];
        let both: Option<Vec<String>> = match (name.as_str(), arguments) {
            ("nullable", None) => {
                translated.nullable = true;
                continue;
            }
            ("sometimes", None) => {
                translated.sometimes = true;
                continue;
            }
            ("integer" | "numeric" | "boolean" | "array", None) => continue,
            (
                "bail" | "required" | "filled" | "present" | "string" | "email" | "alpha"
                | "alpha_num" | "alpha_dash" | "ascii" | "lowercase" | "uppercase" | "confirmed"
                | "date" | "json" | "ip" | "ipv4" | "ipv6" | "ulid" | "mac_address" | "hex_color"
                | "accepted" | "declined" | "distinct" | "prohibited" | "missing" | "timezone"
                | "list",
                None,
            ) => Some(simple(&name)),
            ("uuid", None) => Some(vec!["Rule::uuid(None)".to_owned()]),
            ("url", None) => Some(vec![r#"Rule::url(["http", "https"])"#.to_owned()]),
            ("min", Some(value)) => bound(lower, value).map(|rule| vec![rule]),
            ("max", Some(value)) => bound(upper, value).map(|rule| vec![rule]),
            ("between", Some(value)) => {
                two(value, &|text: &str| size.argument(text)).map(|(low, high)| match size {
                    Size::Value => vec![format!("Rule::between({low}, {high})")],
                    _ => vec![
                        format!("Rule::{lower}({low})"),
                        format!("Rule::{upper}({high})"),
                    ],
                })
            }
            ("size", Some(value)) => size.argument(value).map(|value| {
                vec![
                    format!("Rule::{lower}({value})"),
                    format!("Rule::{upper}({value})"),
                ]
            }),
            ("digits", Some(value)) => {
                count(value).map(|value| vec![format!("Rule::digits({value})")])
            }
            ("min_digits", Some(value)) => {
                count(value).map(|value| vec![format!("Rule::min_digits({value})")])
            }
            ("max_digits", Some(value)) => {
                count(value).map(|value| vec![format!("Rule::max_digits({value})")])
            }
            ("decimal", Some(value)) => match value.split_once(',') {
                Some(_) => two(value, &count)
                    .map(|(low, high)| vec![format!("Rule::decimal_between({low}, {high})")]),
                None => count(value).map(|value| vec![format!("Rule::decimal({value})")]),
            },
            ("digits_between", Some(value)) => two(value, &count)
                .map(|(low, high)| vec![format!("Rule::digits_between({low}, {high})")]),
            ("in", Some(values)) => Some(vec![format!("Rule::one_of({})", list(values))]),
            ("not_in", Some(values)) => Some(vec![format!("Rule::not_one_of({})", list(values))]),
            ("starts_with" | "ends_with", Some(values)) => {
                Some(vec![format!("Rule::{name}({})", list(values))])
            }
            (
                "same" | "different" | "gt" | "gte" | "lt" | "lte" | "after" | "before"
                | "after_or_equal" | "before_or_equal",
                Some(other),
            ) => Some(vec![format!("Rule::{name}({:?})", other.trim())]),
            ("regex", Some(pattern)) => {
                let pattern = pattern.trim().trim_matches('/');
                Some(vec![format!(
                    "Rule::regex({pattern:?}).expect(\"the pattern is a valid regular expression\")"
                )])
            }
            ("unique", arguments) => {
                let (unique_table, column) = table_and_column(arguments, table, field);
                translated.tuple = true;
                translated.database = true;
                if unique_table == table {
                    translated
                        .create
                        .push(format!("Rule::unique({model}::{column})"));
                    translated
                        .update
                        .push(format!("Rule::unique({model}::{column}).ignore(*id)"));
                } else {
                    let rule = format!("Rule::unique_in::<String>({unique_table:?}, {column:?})");
                    translated.create.push(rule.clone());
                    translated.update.push(rule);
                }
                continue;
            }
            ("exists", arguments) => {
                let (exists_table, column) = table_and_column(arguments, table, field);
                translated.tuple = true;
                translated.database = true;
                let decoded = if column == "id" || column.ends_with("_id") {
                    "i64"
                } else {
                    "String"
                };
                Some(vec![format!(
                    "Rule::exists_in::<{decoded}>({exists_table:?}, {column:?})"
                )])
            }
            _ => None,
        };
        match both {
            Some(rules) => {
                translated.create.extend(rules.iter().cloned());
                translated.update.extend(rules);
            }
            None => translated.unknown.push(rule.clone()),
        }
    }
    translated
}

/// The table and column of `unique:table,column` or `exists:table,column`, which default to the
/// model's table and the field.
fn table_and_column(arguments: Option<&str>, table: &str, field: &str) -> (String, String) {
    let mut parts = arguments.unwrap_or_default().split(',').map(str::trim);
    let named_table = parts
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(table);
    let column = parts
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(field);
    (named_table.to_owned(), column.to_owned())
}

/// The Rust of `Rules::new()` with every field's rules, for one action, indented for a match
/// arm, and whether it uses `DatabaseRules`.
pub(crate) fn rules_code(
    fields: &[FieldRules],
    model: &str,
    table: &str,
    update: bool,
) -> (String, bool, bool) {
    let mut code = String::from("Rules::new()");
    let mut database = false;
    let mut uses_id = false;
    for field in fields {
        let translated = translate(&field.field, &field.rules, model, table);
        database |= translated.database;
        for unknown in &translated.unknown {
            code.push_str(&format!(
                "\n                // `{unknown}` on {} has no rule here yet; add it with `Rule::custom`.",
                field.field
            ));
        }
        if translated.sometimes {
            code.push_str(&format!("\n                .sometimes({:?})", field.field));
        }
        if translated.nullable {
            code.push_str(&format!("\n                .nullable({:?})", field.field));
        }
        let rules = if update {
            &translated.update
        } else {
            &translated.create
        };
        uses_id |= update && rules.iter().any(|rule| rule.contains("*id"));
        if rules.is_empty() {
            continue;
        }
        // A database rule is a builder of its own type, so a list with one goes in a tuple...
        let list = if translated.tuple && rules.len() > 1 {
            format!("({})", rules.join(", "))
        } else {
            format!("[{}]", rules.join(", "))
        };
        code.push_str(&format!(
            "\n                .field({:?}, {list})",
            field.field
        ));
    }
    (code, database, uses_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_split_at_the_next_field_only() {
        let fields =
            parse("title=>required|min:2, content=>sometimes|min:10,status=>in:draft,published")
                .unwrap();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].field, "title");
        assert_eq!(fields[0].rules, ["required", "min:2"]);
        assert_eq!(fields[1].rules, ["sometimes", "min:10"]);
        assert_eq!(fields[2].rules, ["in:draft,published"]);
        assert!(parse("title").is_err());
        assert!(parse("ti tle=>required").is_err());
        assert_eq!(parse("").unwrap(), []);
    }

    #[test]
    fn rules_become_rust() {
        let translated = translate(
            "slug",
            &[
                "required".to_owned(),
                "max:255".to_owned(),
                "unique".to_owned(),
                "shiny".to_owned(),
            ],
            "Post",
            "posts",
        );
        assert_eq!(
            translated.create,
            [
                "Rule::required()",
                "Rule::max_length(255)",
                "Rule::unique(Post::slug)"
            ]
        );
        assert_eq!(translated.update[2], "Rule::unique(Post::slug).ignore(*id)");
        assert!(translated.tuple);
        assert_eq!(translated.unknown, ["shiny"]);

        let translated = translate("email", &["unique:users,email".to_owned()], "Post", "posts");
        assert_eq!(
            translated.create,
            [r#"Rule::unique_in::<String>("users", "email")"#]
        );
        let translated = translate("user_id", &["exists:users,id".to_owned()], "Post", "posts");
        assert_eq!(
            translated.create,
            [r#"Rule::exists_in::<i64>("users", "id")"#]
        );
        let translated = translate(
            "status",
            &["in:draft,published".to_owned(), "nullable".to_owned()],
            "Post",
            "posts",
        );
        assert_eq!(
            translated.create,
            [r#"Rule::one_of(["draft", "published"])"#]
        );
        assert!(translated.nullable);
    }

    #[test]
    fn size_rules_measure_what_the_other_rules_say() {
        let rules = |list: &[&str]| -> Vec<String> {
            translate(
                "field",
                &list
                    .iter()
                    .map(|rule| (*rule).to_owned())
                    .collect::<Vec<_>>(),
                "Post",
                "posts",
            )
            .create
        };
        assert_eq!(
            rules(&["min:3", "max:255"]),
            ["Rule::min_length(3)", "Rule::max_length(255)"]
        );
        assert_eq!(
            rules(&["integer", "min:0", "max:1000"]),
            ["Rule::min_value(0)", "Rule::max_value(1000)"]
        );
        assert_eq!(
            rules(&["numeric", "between:0.5,9.5"]),
            ["Rule::between(0.5, 9.5)"]
        );
        assert_eq!(
            rules(&["between:2,40"]),
            ["Rule::min_length(2)", "Rule::max_length(40)"]
        );
        assert_eq!(rules(&["array", "max:5"]), ["Rule::max_items(5)"]);
        assert_eq!(
            rules(&["list", "size:2"]),
            ["Rule::list()", "Rule::min_items(2)", "Rule::max_items(2)"]
        );
        assert_eq!(rules(&["image", "max:2048"]), ["Rule::max_kilobytes(2048)"]);
        assert_eq!(
            rules(&["decimal:1,2", "max:99.99"]),
            ["Rule::decimal_between(1, 2)", "Rule::max_value(99.99)"]
        );
        assert_eq!(rules(&["boolean"]), Vec::<String>::new());
        let translated = translate(
            "votes",
            &["integer".to_owned(), "min:x".to_owned()],
            "Post",
            "posts",
        );
        assert!(translated.create.is_empty());
        assert_eq!(translated.unknown, ["min:x"]);
    }

    #[test]
    fn the_rules_code_has_every_field() {
        let fields = parse("title=>required|min:2,slug=>required|unique").unwrap();
        let (create, database, uses_id) = rules_code(&fields, "Post", "posts", false);
        assert!(database);
        assert!(!uses_id);
        assert!(
            create.contains(r#".field("title", [Rule::required(), Rule::min_length(2)])"#),
            "{create}"
        );
        assert!(
            create.contains(r#".field("slug", (Rule::required(), Rule::unique(Post::slug)))"#),
            "{create}"
        );
        let (update, _, uses_id) = rules_code(&fields, "Post", "posts", true);
        assert!(uses_id);
        assert!(update.contains(".ignore(*id)"), "{update}");
    }
}
