//! The `--fillable` option: columns, with the PHP package's `name:type:modifier` syntax.

use heck::ToSnakeCase;

use super::names::is_keyword;
use crate::Error;

/// A column of `--fillable`, such as `title:string` or `price:decimal(8,2):default(0)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    /// The column's name, which is the field's name too.
    pub(crate) name: String,
    /// The schema builder's method, such as `string` or `big_integer`.
    pub(crate) method: &'static str,
    /// The arguments after the name, such as `8, 2` for a decimal.
    pub(crate) arguments: Option<String>,
    /// The field's Rust type, without `Option`.
    pub(crate) rust_type: &'static str,
    /// What the type needs imported, such as `laravel::time::Timestamp`.
    pub(crate) import: Option<&'static str>,
    /// Whether the column is nullable.
    pub(crate) nullable: bool,
    /// The modifiers to call, such as `.unique()` or `.default(0)`.
    pub(crate) modifiers: Vec<String>,
    /// Whether the column has a database default, which the model marks `#[default]`.
    pub(crate) has_default: bool,
}

impl Column {
    /// The field's type, such as `Option<String>`.
    pub(crate) fn field_type(&self) -> String {
        if self.nullable {
            format!("Option<{}>", self.rust_type)
        } else {
            self.rust_type.to_owned()
        }
    }

    /// Whether the column is text, which a search compares with `like`.
    pub(crate) fn is_text(&self) -> bool {
        self.rust_type == "String"
    }

    /// Whether a request may search the column: not JSON or bytes.
    pub(crate) fn is_searchable(&self) -> bool {
        !matches!(self.rust_type, "serde_json::Value" | "Vec<u8>")
    }

    /// The migration's line, such as `table.string("title").nullable();`.
    pub(crate) fn migration_line(&self) -> String {
        let arguments = match &self.arguments {
            Some(arguments) => format!("{:?}, {arguments}", self.name),
            None => format!("{:?}", self.name),
        };
        let mut line = format!("table.{}({arguments})", self.method);
        if self.nullable {
            line.push_str(".nullable()");
        }
        for modifier in &self.modifiers {
            line.push('.');
            line.push_str(modifier);
        }
        line.push(';');
        line
    }
}

/// Splits `text` at the commas that aren't inside parentheses.
pub(crate) fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    parts.push(current);
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Reads `--fillable`, such as `title:string,body:text:nullable,price:decimal(8,2)`. A column
/// without a type is a string, as in `title,body`.
pub(crate) fn parse(fillable: &str) -> Result<Vec<Column>, Error> {
    let invalid = |problem: String| Error::InvalidName {
        name: fillable.to_owned(),
        kind: "--fillable list",
        problem,
    };
    let mut columns: Vec<Column> = Vec::new();
    for entry in split_top_level(fillable) {
        let mut parts = split_colons(&entry).into_iter();
        let raw = parts.next().unwrap_or_default();
        if raw.is_empty()
            || !raw
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            return Err(invalid(format!(
                "`{entry}` doesn't start with a column name"
            )));
        }
        let name = raw.to_snake_case();
        if name.starts_with(|character: char| character.is_ascii_digit()) || is_keyword(&name) {
            return Err(invalid(format!("`{name}` can't name a field")));
        }
        if ["id", "created_at", "updated_at"].contains(&name.as_str()) {
            return Err(invalid(format!(
                "every generated model has `{name}` already; leave it out of --fillable"
            )));
        }
        if columns.iter().any(|column| column.name == name) {
            return Err(invalid(format!("`{name}` is listed twice")));
        }

        let kind = parts.next().unwrap_or_else(|| "string".to_owned());
        let (method_name, arguments) = call(&kind);
        let Some((method, rust_type, import, unsigned)) = column_type(&method_name) else {
            return Err(invalid(format!(
                "`{method_name}` isn't a column type the generator knows; use string, text, integer, big_integer, boolean, decimal, float, double, date, date_time, time, timestamp, json, uuid or foreign_id"
            )));
        };
        if method == "decimal" && arguments.is_none() {
            return Err(invalid(format!(
                "`{name}` needs its precision, as {name}:decimal(8,2)"
            )));
        }

        let mut column = Column {
            name,
            method,
            arguments,
            rust_type,
            import,
            nullable: false,
            modifiers: Vec::new(),
            has_default: false,
        };
        if unsigned {
            column.modifiers.push("unsigned()".to_owned());
        }
        for modifier in parts {
            let (modifier_name, modifier_arguments) = call(&modifier);
            match (modifier_name.as_str(), modifier_arguments) {
                ("nullable", None) => column.nullable = true,
                ("unique" | "index" | "unsigned", None) => {
                    column.modifiers.push(format!("{modifier_name}()"))
                }
                ("default", Some(value)) => {
                    column
                        .modifiers
                        .push(format!("default({})", default_value(&value)));
                    column.has_default = true;
                }
                _ => {
                    return Err(invalid(format!(
                        "`{modifier}` isn't a modifier the generator knows; use nullable, unique, index, unsigned or default(..)"
                    )));
                }
            }
        }
        columns.push(column);
    }
    Ok(columns)
}

/// Splits `name:type:modifier` at the colons that aren't inside parentheses.
fn split_colons(entry: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut current = String::new();
    for character in entry.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                parts.push(std::mem::take(&mut current).trim().to_owned());
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    parts.push(current.trim().to_owned());
    parts
}

/// Splits `decimal(8,2)` into the method `decimal` and its arguments `8, 2`.
fn call(text: &str) -> (String, Option<String>) {
    match text.split_once('(') {
        Some((name, rest)) => {
            let arguments = rest
                .trim_end_matches(')')
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(", ");
            (name.trim().to_snake_case(), Some(arguments))
        }
        None => (text.trim().to_snake_case(), None),
    }
}

/// A default value as Rust: numbers and `true`/`false` as they are, anything else as a string.
fn default_value(value: &str) -> String {
    let value = value
        .trim()
        .trim_matches(|character| character == '\'' || character == '"');
    if value.parse::<f64>().is_ok() || value == "true" || value == "false" {
        value.to_owned()
    } else {
        format!("{value:?}")
    }
}

/// The schema method, the Rust type, its import and whether the PHP type is unsigned, for a PHP
/// or Rust column type.
fn column_type(name: &str) -> Option<(&'static str, &'static str, Option<&'static str>, bool)> {
    let (name, unsigned) = match name.strip_prefix("unsigned_") {
        Some(rest) => (rest, true),
        None => (name, false),
    };
    let found = match name {
        "string" => ("string", "String", None),
        "char" => ("char", "String", None),
        "text" => ("text", "String", None),
        "tiny_text" => ("tiny_text", "String", None),
        "medium_text" => ("medium_text", "String", None),
        "long_text" => ("long_text", "String", None),
        "integer" => ("integer", "i64", None),
        "tiny_integer" => ("tiny_integer", "i64", None),
        "small_integer" => ("small_integer", "i64", None),
        "medium_integer" => ("medium_integer", "i64", None),
        "big_integer" => ("big_integer", "i64", None),
        "foreign_id" => ("foreign_id", "i64", None),
        "boolean" | "bool" => ("boolean", "bool", None),
        "float" => ("float", "f64", None),
        "double" => ("double", "f64", None),
        "decimal" => ("decimal", "Decimal", Some("laravel::numeric::Decimal")),
        "date" => ("date", "Date", Some("laravel::time::civil::Date")),
        "date_time" | "datetime" => (
            "date_time",
            "DateTime",
            Some("laravel::time::civil::DateTime"),
        ),
        "time" => ("time", "Time", Some("laravel::time::civil::Time")),
        "timestamp" => ("timestamp", "Timestamp", Some("laravel::time::Timestamp")),
        "json" => ("json", "serde_json::Value", None),
        "jsonb" => ("jsonb", "serde_json::Value", None),
        "uuid" => ("uuid", "Uuid", Some("laravel::str::Uuid")),
        "binary" => ("binary", "Vec<u8>", None),
        _ => return None,
    };
    Some((found.0, found.1, found.2, unsigned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_php_syntax_reads() {
        let columns = parse("title:string, content:text:nullable, price:decimal(8,2):default(0), votes:unsignedInteger, published:boolean:default(false), slug:string:unique, author").unwrap();
        assert_eq!(columns.len(), 7);
        assert_eq!(columns[0].migration_line(), r#"table.string("title");"#);
        assert_eq!(
            columns[1].migration_line(),
            r#"table.text("content").nullable();"#
        );
        assert_eq!(columns[1].field_type(), "Option<String>");
        assert_eq!(
            columns[2].migration_line(),
            r#"table.decimal("price", 8, 2).default(0);"#
        );
        assert!(columns[2].has_default);
        assert_eq!(columns[2].import, Some("laravel::numeric::Decimal"));
        assert_eq!(
            columns[3].migration_line(),
            r#"table.integer("votes").unsigned();"#
        );
        assert_eq!(
            columns[4].migration_line(),
            r#"table.boolean("published").default(false);"#
        );
        assert_eq!(
            columns[5].migration_line(),
            r#"table.string("slug").unique();"#
        );
        assert_eq!(columns[6].migration_line(), r#"table.string("author");"#);
        assert!(columns[0].is_text());
        assert!(!columns[3].is_text());
    }

    #[test]
    fn mistakes_are_refused() {
        for fillable in [
            "title:strin",
            "id:integer",
            "title:string,title:text",
            "type:string",
            "price:decimal",
            "title:string:shiny",
            "9lives:string",
            "ti-tle:string",
        ] {
            assert!(parse(fillable).is_err(), "{fillable}");
        }
        assert_eq!(parse("").unwrap(), []);
        assert_eq!(parse("firstName").unwrap()[0].name, "first_name");
    }

    #[test]
    fn defaults_are_rust_values() {
        let columns = parse("status:string:default(draft),label:string:default('it''s')").unwrap();
        assert_eq!(
            columns[0].migration_line(),
            r#"table.string("status").default("draft");"#
        );
        assert!(
            columns[1]
                .migration_line()
                .starts_with(r#"table.string("label").default(""#)
        );
    }
}
